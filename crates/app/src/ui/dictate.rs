use std::ops::Range;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{Context, KeyUpEvent, Modifiers, ModifiersChangedEvent, Task};
use tau_services::{listen, secretary};

const TAP: Duration = Duration::from_millis(350);
const PREVIEW_EVERY: Duration = Duration::from_millis(600);
const PROMPT_CHARS: usize = 600;

pub const DEFAULT_KEY: &str = "ctrl-space";
pub const DEFAULT_VERBATIM_KEY: &str = "ctrl-shift-space";

pub fn keys() -> (String, String) {
    (
        tau_config::settings().dictation.key.unwrap_or_else(|| DEFAULT_KEY.into()),
        tau_config::settings().dictation.verbatim_key.unwrap_or_else(|| DEFAULT_VERBATIM_KEY.into()),
    )
}

#[derive(Default)]
pub struct Dictation {
    recorder: Option<listen::Recorder>,
    opening: bool,
    began: Option<Instant>,
    latched: bool,
    verbatim: bool,
    at: usize,
    heard: Option<Range<usize>>,
    previewing: bool,
    working: bool,
    pub status: Option<String>,
    pub history: Vec<(String, usize)>,
    ticker: Option<Task<()>>,
    fetching: bool,
}

impl Dictation {
    pub fn active(&self) -> bool {
        self.recorder.is_some() || self.opening || self.working
    }

    pub fn heard(&self) -> Option<Range<usize>> {
        self.heard.clone()
    }

    pub fn level(&self) -> Option<f32> {
        self.recorder.as_ref().map(|r| r.level())
    }
}

fn prompt_from(text: &str, at: usize) -> String {
    let before = &text[..at];
    let mut start = before.len().saturating_sub(PROMPT_CHARS);
    while !before.is_char_boundary(start) {
        start += 1;
    }
    before[start..].to_string()
}

/// What dictation works in: a text, a cursor, and how what's heard is put in and kept.
pub trait Dictated: Sized + 'static {
    fn dictation(&self) -> &Dictation;
    fn dictation_mut(&mut self) -> &mut Dictation;
    fn dictated(&self) -> &str;
    /// The cursor, what's selected let go of.
    fn collapse(&mut self) -> usize;
    /// `range` shown as `text` while it's being heard, the cursor after it: not kept yet.
    fn show(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>);
    /// The text, `was` before dictation, now `now`, the cursor at `at`: kept, as a change that can be undone.
    fn keep(&mut self, was: String, now: String, at: usize, cx: &mut Context<Self>);

    fn listen_pressed(&mut self, verbatim: bool, cx: &mut Context<Self>) {
        let d = self.dictation_mut();
        if d.working || d.opening {
            return;
        }
        if d.recorder.is_some() {
            if d.latched {
                self.finish_listening(true, cx);
            }
            return;
        }
        if !listen::have_model() {
            self.fetch_model(cx);
            return;
        }
        self.start_listening(verbatim, cx);
    }

    /// The mic pressed: listening till it's pressed again, then what's heard is kept.
    fn listen_clicked(&mut self, cx: &mut Context<Self>) {
        let d = self.dictation();
        if d.working {
            return;
        }
        if d.recorder.is_some() || d.opening {
            self.finish_listening(true, cx);
            return;
        }
        self.listen_pressed(false, cx);
        let d = self.dictation_mut();
        if d.opening {
            d.latched = true;
            d.status = Some("listening… press the mic again to stop".into());
        }
    }

    /// Its color: red while it listens, the accent while what's heard is worked on.
    fn mic_color(&self) -> tau_protocol::Color {
        let d = self.dictation();
        match () {
            _ if d.recorder.is_some() || d.opening => tau_protocol::Color::Danger,
            _ if d.working || d.fetching => tau_protocol::Color::Accent,
            _ => tau_protocol::Color::Muted,
        }
    }

    fn fetch_model(&mut self, cx: &mut Context<Self>) {
        if self.dictation_mut().fetching {
            return;
        }
        self.dictation_mut().fetching = true;
        self.dictation_mut().status = Some("fetching the speech model…".into());
        cx.notify();
        let (progress_tx, mut progress_rx) = futures::channel::mpsc::unbounded::<(u64, u64)>();
        let (done_tx, done_rx) = oneshot::channel();
        std::thread::spawn(move || {
            let mut last = 0u64;
            let result = listen::fetch(&mut |got, total| {
                if got - last > 8 << 20 {
                    last = got;
                    let _ = progress_tx.unbounded_send((got, total));
                }
            });
            let _ = done_tx.send(result.map(|_| ()));
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some((got, total)) = progress_rx.next().await {
                let shown = match (got * 100).checked_div(total) {
                    Some(percent) => format!("fetching the speech model: {percent}%"),
                    None => format!("fetching the speech model: {} MB", got >> 20),
                };
                if this
                    .update(cx, |f, cx| {
                        f.dictation_mut().status = Some(shown);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = done_rx.await.unwrap_or(Err("stopped".into()));
            this.update(cx, |f, cx| {
                f.dictation_mut().fetching = false;
                f.dictation_mut().status = match result {
                    Ok(()) => Some("speech model ready: hold the key and speak".into()),
                    Err(e) => Some(e),
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_listening(&mut self, verbatim: bool, cx: &mut Context<Self>) {
        let d = self.dictation_mut();
        d.opening = true;
        d.began = Some(Instant::now());
        d.latched = false;
        d.verbatim = verbatim;
        d.status = Some("listening…".into());
        let at = self.collapse();
        self.dictation_mut().at = at;
        cx.notify();
        let (send, opened) = oneshot::channel();
        std::thread::spawn(move || {
            let _ = std::thread::spawn(listen::warm);
            let _ = send.send(listen::Recorder::start());
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await.unwrap_or(Err("the microphone went away".into()));
            this.update(cx, |f, cx| {
                let d = f.dictation_mut();
                d.opening = false;
                match opened {
                    Ok(recorder) if d.status.is_some() => {
                        d.recorder = Some(recorder);
                        f.start_ticker(cx);
                    }
                    Ok(_) => {}
                    Err(e) => d.status = Some(e),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        self.dictation_mut().ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PREVIEW_EVERY).await;
                let Ok(next) = this.update(cx, |f, cx| {
                    cx.notify();
                    let d = f.dictation_mut();
                    let recorder = d.recorder.as_ref()?;
                    if d.previewing {
                        return Some(None);
                    }
                    d.previewing = true;
                    Some(Some((recorder.audio(), prompt_from(f.dictated(), f.dictation().at))))
                }) else {
                    return;
                };
                let Some(next) = next else { return };
                let Some((audio, prompt)) = next else { continue };
                let heard = cx.background_executor().spawn(async move { listen::transcribe(&audio, &prompt) }).await;
                let going = this.update(cx, |f, cx| {
                    f.dictation_mut().previewing = false;
                    if f.dictation_mut().recorder.is_none() {
                        return false;
                    }
                    if let Ok(heard) = heard {
                        f.show_heard(&heard, cx);
                    }
                    true
                });
                if !matches!(going, Ok(true)) {
                    return;
                }
            }
        }));
    }

    fn show_heard(&mut self, heard: &str, cx: &mut Context<Self>) {
        let at = self.dictation().at;
        let len = self.dictated().len();
        let range = self.dictation().heard.clone().unwrap_or(at..at);
        let range = range.start.min(len)..range.end.min(len);
        let before = self.dictated()[..range.start].chars().next_back().is_some_and(|c| !c.is_whitespace());
        let shown = if heard.is_empty() {
            String::new()
        } else if before {
            format!(" {heard}")
        } else {
            heard.to_string()
        };
        let end = range.start + shown.len();
        self.show(range.clone(), &shown, cx);
        self.dictation_mut().heard = (!shown.is_empty()).then_some(range.start..end);
    }

    fn drop_heard(&mut self, cx: &mut Context<Self>) {
        if let Some(range) = self.dictation_mut().heard.take() {
            let len = self.dictated().len();
            self.show(range.start.min(len)..range.end.min(len), "", cx);
        }
    }

    /// The text as it'd be without what's being heard.
    fn unheard(&self) -> String {
        let mut text = self.dictated().to_string();
        if let Some(range) = self.dictation().heard.clone() {
            text.replace_range(range.start.min(text.len())..range.end.min(text.len()), "");
        }
        text
    }

    fn listen_key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        let (key, verbatim_key) = keys();
        let released = &event.keystroke.key;
        let ours = |binding: &str| binding.rsplit('-').next().is_some_and(|k| k == released);
        if ours(&key) || ours(&verbatim_key) {
            self.released(cx);
        }
    }

    fn listen_modifiers(&mut self, event: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        let (key, verbatim_key) = keys();
        let binding = if self.dictation_mut().verbatim { verbatim_key } else { key };
        if !held(&binding, &event.modifiers) {
            self.released(cx);
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        let d = self.dictation_mut();
        if d.latched || !(d.recorder.is_some() || d.opening) {
            return;
        }
        if d.began.is_some_and(|b| b.elapsed() < TAP) {
            d.latched = true;
            d.status = Some("listening… press the key again to stop".into());
            cx.notify();
            return;
        }
        self.finish_listening(true, cx);
    }

    fn cancel_listening(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dictation_mut().active() {
            if self.dictation_mut().status.take().is_some() {
                cx.notify();
                return true;
            }
            return false;
        }
        self.finish_listening(false, cx);
        true
    }

    fn finish_listening(&mut self, keep: bool, cx: &mut Context<Self>) {
        let d = self.dictation_mut();
        d.ticker = None;
        d.latched = false;
        let recorder = d.recorder.take();
        if !keep || recorder.is_none() {
            d.opening = false;
            d.working = false;
            d.status = None;
            self.drop_heard(cx);
            cx.notify();
            return;
        }
        let recorder = recorder.expect("recording");
        d.working = true;
        d.status = Some("hearing…".into());
        cx.notify();
        let verbatim = d.verbatim;
        let at = d.at;
        let prompt = prompt_from(self.dictated(), at);
        let (send, heard) = oneshot::channel();
        std::thread::spawn(move || {
            let audio = recorder.stop();
            let _ = send.send(listen::transcribe(&audio, &prompt));
        });
        cx.spawn(async move |this, cx| {
            let heard = heard.await.unwrap_or(Err("stopped".into()));
            let next = this.update(cx, |f, cx| f.heard(heard, verbatim, at, cx));
            let Ok(Some((draft, cursor, said))) = next else { return };
            let asked = (draft.clone(), cursor, said);
            let revised = cx.background_executor().spawn(async move { secretary::revise(&asked.0, asked.1, &asked.2) }).await;
            this.update(cx, |f, cx| f.revised(revised, draft, cursor, cx)).ok();
        })
        .detach();
    }

    fn heard(&mut self, heard: Result<String, String>, verbatim: bool, at: usize, cx: &mut Context<Self>) -> Option<(String, usize, String)> {
        if !self.dictation_mut().working {
            return None;
        }
        match heard {
            Ok(said) if said.is_empty() => {
                self.drop_heard(cx);
                self.dictation_mut().working = false;
                self.dictation_mut().status = Some("heard nothing".into());
                None
            }
            Ok(said) => {
                self.show_heard(&said, cx);
                if verbatim {
                    self.keep_heard(cx);
                    return None;
                }
                self.dictation_mut().status = Some("revising…".into());
                let draft = self.unheard();
                let at = at.min(draft.len());
                Some((draft, at, said))
            }
            Err(e) => {
                self.drop_heard(cx);
                self.dictation_mut().working = false;
                self.dictation_mut().status = Some(e);
                None
            }
        }
    }

    fn revised(&mut self, revised: Result<secretary::Revised, String>, draft: String, cursor: usize, cx: &mut Context<Self>) {
        if !self.dictation_mut().working {
            return;
        }
        self.dictation_mut().working = false;
        match revised {
            Ok(revised) => {
                self.drop_heard(cx);
                self.dictation_mut().history.push((draft.clone(), cursor));
                self.dictation_mut().status = None;
                let at = revised.cursor.min(revised.text.len());
                let at = (0..=at).rev().find(|&i| revised.text.is_char_boundary(i)).unwrap_or(0);
                self.keep(draft, revised.text, at, cx);
            }
            Err(e) => {
                self.keep_heard(cx);
                self.dictation_mut().status = Some(format!("kept as heard; the secretary: {e}"));
            }
        }
        cx.notify();
    }

    fn keep_heard(&mut self, cx: &mut Context<Self>) {
        let was = self.unheard();
        let now = self.dictated().to_string();
        let d = self.dictation_mut();
        d.working = false;
        d.status = None;
        let Some(range) = d.heard.take() else {
            cx.notify();
            return;
        };
        d.history.push((was.clone(), range.start));
        self.show(range.clone(), "", cx);
        self.keep(was, now, range.end, cx);
    }
}

fn held(binding: &str, now: &Modifiers) -> bool {
    let parts: Vec<&str> = binding.split('-').collect();
    let wanted = &parts[..parts.len().saturating_sub(1)];
    wanted.iter().all(|m| match *m {
        "ctrl" => now.control,
        "alt" => now.alt,
        "shift" => now.shift,
        "cmd" => now.platform,
        "fn" => now.function,
        _ => true,
    })
}

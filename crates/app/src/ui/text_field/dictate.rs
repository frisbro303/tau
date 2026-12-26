use std::ops::Range;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{Context, KeyUpEvent, Modifiers, ModifiersChangedEvent, Task};
use tau_services::{listen, secretary};

use super::{TextField, TextFieldEvent};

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
pub(super) struct Dictation {
    recorder: Option<listen::Recorder>,
    opening: bool,
    began: Option<Instant>,
    latched: bool,
    verbatim: bool,
    at: usize,
    heard: Option<Range<usize>>,
    previewing: bool,
    working: bool,
    pub(super) status: Option<String>,
    history: Vec<(String, usize)>,
    ticker: Option<Task<()>>,
    fetching: bool,
}

impl Dictation {
    pub(super) fn active(&self) -> bool {
        self.recorder.is_some() || self.opening || self.working
    }

    pub(super) fn heard(&self) -> Option<Range<usize>> {
        self.heard.clone()
    }

    pub(super) fn level(&self) -> Option<f32> {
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

impl TextField {
    pub(super) fn listen_pressed(&mut self, verbatim: bool, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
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

    fn fetch_model(&mut self, cx: &mut Context<Self>) {
        if self.dictation.fetching {
            return;
        }
        self.dictation.fetching = true;
        self.dictation.status = Some("fetching the speech model…".into());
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
                        f.dictation.status = Some(shown);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = done_rx.await.unwrap_or(Err("stopped".into()));
            this.update(cx, |f, cx| {
                f.dictation.fetching = false;
                f.dictation.status = match result {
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
        let d = &mut self.dictation;
        d.opening = true;
        d.began = Some(Instant::now());
        d.latched = false;
        d.verbatim = verbatim;
        d.status = Some("listening…".into());
        let at = self.selected.end.min(self.text.len());
        self.selected = at..at;
        self.dictation.at = at;
        cx.notify();
        let (send, opened) = oneshot::channel();
        std::thread::spawn(move || {
            let _ = std::thread::spawn(listen::warm);
            let _ = send.send(listen::Recorder::start());
        });
        cx.spawn(async move |this, cx| {
            let opened = opened.await.unwrap_or(Err("the microphone went away".into()));
            this.update(cx, |f, cx| {
                let d = &mut f.dictation;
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
        self.dictation.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PREVIEW_EVERY).await;
                let Ok(next) = this.update(cx, |f, cx| {
                    cx.notify();
                    let d = &mut f.dictation;
                    let recorder = d.recorder.as_ref()?;
                    if d.previewing {
                        return Some(None);
                    }
                    d.previewing = true;
                    Some(Some((recorder.audio(), prompt_from(&f.text, f.dictation.at))))
                }) else {
                    return;
                };
                let Some(next) = next else { return };
                let Some((audio, prompt)) = next else { continue };
                let heard = cx.background_executor().spawn(async move { listen::transcribe(&audio, &prompt) }).await;
                let going = this.update(cx, |f, cx| {
                    f.dictation.previewing = false;
                    if f.dictation.recorder.is_none() {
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
        let range = self.dictation.heard.clone().unwrap_or(self.dictation.at..self.dictation.at);
        let range = range.start.min(self.text.len())..range.end.min(self.text.len());
        let before = self.text[..range.start].chars().next_back().is_some_and(|c| !c.is_whitespace());
        let shown = if heard.is_empty() {
            String::new()
        } else if before {
            format!(" {heard}")
        } else {
            heard.to_string()
        };
        self.text.replace_range(range.clone(), &shown);
        let end = range.start + shown.len();
        self.dictation.heard = (!shown.is_empty()).then_some(range.start..end);
        self.selected = end..end;
        self.reversed = false;
        cx.notify();
    }

    fn drop_heard(&mut self) {
        if let Some(range) = self.dictation.heard.take() {
            let range = range.start.min(self.text.len())..range.end.min(self.text.len());
            self.text.replace_range(range.clone(), "");
            self.selected = range.start..range.start;
        }
    }

    pub(super) fn listen_key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        let (key, verbatim_key) = keys();
        let released = &event.keystroke.key;
        let ours = |binding: &str| binding.rsplit('-').next().is_some_and(|k| k == released);
        if ours(&key) || ours(&verbatim_key) {
            self.released(cx);
        }
    }

    pub(super) fn listen_modifiers(&mut self, event: &ModifiersChangedEvent, cx: &mut Context<Self>) {
        let (key, verbatim_key) = keys();
        let binding = if self.dictation.verbatim { verbatim_key } else { key };
        if !held(&binding, &event.modifiers) {
            self.released(cx);
        }
    }

    fn released(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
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

    pub(super) fn cancel_listening(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dictation.active() {
            if self.dictation.status.take().is_some() {
                cx.notify();
                return true;
            }
            return false;
        }
        self.finish_listening(false, cx);
        true
    }

    fn finish_listening(&mut self, keep: bool, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        d.ticker = None;
        d.latched = false;
        let recorder = d.recorder.take();
        if !keep || recorder.is_none() {
            d.opening = false;
            d.working = false;
            d.status = None;
            self.drop_heard();
            cx.notify();
            return;
        }
        let recorder = recorder.expect("recording");
        d.working = true;
        d.status = Some("hearing…".into());
        cx.notify();
        let verbatim = d.verbatim;
        let at = d.at;
        let prompt = prompt_from(&self.text, at);
        let (send, heard) = oneshot::channel();
        std::thread::spawn(move || {
            let audio = recorder.stop();
            let _ = send.send(listen::transcribe(&audio, &prompt));
        });
        cx.spawn(async move |this, cx| {
            let heard = heard.await.unwrap_or(Err("stopped".into()));
            let next = this.update(cx, |f, cx| {
                if !f.dictation.working {
                    return None;
                }
                match heard {
                    Ok(said) if said.is_empty() => {
                        f.drop_heard();
                        f.dictation.working = false;
                        f.dictation.status = Some("heard nothing".into());
                        None
                    }
                    Ok(said) => {
                        f.show_heard(&said, cx);
                        if verbatim {
                            f.keep_heard(cx);
                            return None;
                        }
                        f.dictation.status = Some("revising…".into());
                        let heard = f.dictation.heard.clone().unwrap_or(at..at);
                        let mut draft = f.text.clone();
                        draft.replace_range(heard, "");
                        Some((draft, at.min(f.text.len()), said))
                    }
                    Err(e) => {
                        f.drop_heard();
                        f.dictation.working = false;
                        f.dictation.status = Some(e);
                        None
                    }
                }
            });
            let Ok(Some((draft, cursor, said))) = next else { return };
            let asked = (draft.clone(), cursor, said.clone());
            let revised = cx.background_executor().spawn(async move { secretary::revise(&asked.0, asked.1, &asked.2) }).await;
            this.update(cx, |f, cx| {
                if !f.dictation.working {
                    return;
                }
                f.dictation.working = false;
                match revised {
                    Ok(revised) => {
                        f.dictation.heard = None;
                        f.dictation.history.push((draft, cursor));
                        f.dictation.status = None;
                        f.text = revised.text;
                        let at = revised.cursor.min(f.text.len());
                        let at = (0..=at).rev().find(|&i| f.text.is_char_boundary(i)).unwrap_or(0);
                        f.selected = at..at;
                        f.reversed = false;
                        f.marked = None;
                        cx.emit(TextFieldEvent::Changed);
                    }
                    Err(e) => {
                        f.keep_heard(cx);
                        f.dictation.status = Some(format!("kept as heard; the secretary: {e}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn keep_heard(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.dictation;
        d.working = false;
        if let Some(range) = d.heard.take() {
            let mut before = self.text.clone();
            before.replace_range(range.clone(), "");
            d.history.push((before, range.start));
        }
        d.status = None;
        cx.emit(TextFieldEvent::Changed);
        cx.notify();
    }

    pub(super) fn undo_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation.active() {
            return;
        }
        if let Some((text, at)) = self.dictation.history.pop() {
            self.text = text;
            let at = at.min(self.text.len());
            self.selected = at..at;
            self.reversed = false;
            self.marked = None;
            self.dictation.status = None;
            cx.emit(TextFieldEvent::Changed);
            cx.notify();
        }
    }

    pub(super) fn forget_dictation(&mut self) {
        self.dictation.history.clear();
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

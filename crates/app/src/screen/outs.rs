//! What the tree hands out for the screen, done: what plugins ask of their fields (moved past
//! what's been typed since they were told), scrolling, picking, the clipboard, typesetting;
//! fields laid out, the shown session shown, the keys bound, tau relaunched.

use tau_protocol::{Cmd, Mark, Pick, Scroll};

use super::*;

impl Tau {
    /// What the tree has handed out, done, and what comes of that, till there's nothing.
    pub(crate) fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut crossed = vec![];
        loop {
            let outs = self.tree.take_out();
            if outs.is_empty() {
                break;
            }
            for out in outs {
                self.apply(out, &mut crossed, window, cx);
            }
        }
        cx.notify();
    }

    /// `out`, done: editors whose text its plugin changed as it was before what's been typed
    /// since are kept in `crossed`, to be told whole once it's answered.
    pub(super) fn apply(&mut self, out: Out, crossed: &mut Vec<(Id, String)>, window: &mut Window, cx: &mut Context<Self>) {
        match out {
            Out::Screen { at, since, cmd } => {
                let screen = self.screen(at, cx);
                let typed_in = |id: &str| screen.unanswered.iter().any(|(sent, field, _)| *sent > since && field == id);
                match &cmd {
                    // A line set as it was before what's been typed since: what's typed stands,
                    // and its plugin's told it.
                    Cmd::SetField { id, .. } if typed_in(id) && matches!(screen.fields.get(id).map(|f| &f.view), Some(View::Line(_))) => return,
                    Cmd::Edit { id, .. } | Cmd::SetField { id, .. } if typed_in(id) && !crossed.contains(&(at, id.clone())) => crossed.push((at, id.clone())),
                    _ => {}
                }
                let cmd = rebased(screen, cmd, since);
                self.perform(at, cmd, window, cx);
            }
            Out::Answered { at, told } => {
                self.screen(at, cx).unanswered.retain(|(sent, ..)| *sent > told);
                // Its plugin changed an editor's text as it was before what's been typed since:
                // what's typed will reach it as typed in the text without its change, so it's
                // told the text as it is now, whole, after that (as long as its copy, whatever
                // went where).
                let fields: Vec<String> = crossed.iter().filter(|(of, _)| *of == at).map(|(_, field)| field.clone()).collect();
                crossed.retain(|(of, _)| *of != at);
                for field in fields {
                    if let Some(Field { view: View::Text(editor), .. }) = self.screens.get(&at).and_then(|screen| screen.fields.get(&field)) {
                        let text = editor.read(cx).text().to_string();
                        self.send(at, Msg::Edited { field, from: 0, to: text.len(), text }, cx);
                    }
                }
            }
            Out::Laid(at) => self.lay_out(at, window, cx),
            Out::Reset(at) => {
                if let Some(screen) = self.screens.get(&at) {
                    screen.transcript.reset();
                }
            }
            Out::Reloaded(at) => {
                self.screens.remove(&at);
                crate::pick::forget();
                self.screen(at, cx).pinned = true;
            }
            Out::Shown(at) => {
                self.settling.set(Some(Instant::now()));
                self.show(at, window, cx);
            }
            Out::Gone(at) => drop(self.screens.remove(&at)),
            Out::Keys(keys) => crate::keymap(cx, &keys),
            Out::Relaunch(open) => self.relaunch(open, window, cx),
        }
    }

    fn perform(&mut self, at: Id, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen(at, cx);
        let editor = |id: &str| match screen.fields.get(id) {
            Some(Field { view: View::Text(editor), .. }) => Some(editor.clone()),
            _ => None,
        };
        match cmd {
            Cmd::SetField { id, text } => {
                if let Some(field) = screen.fields.get(&id) {
                    field.view.set_text(text, cx);
                }
            }
            Cmd::Edit { id, from, to, text } => {
                if let Some(editor) = editor(&id) {
                    editor.update(cx, |editor, cx| editor.edit(from, to, &text, cx));
                }
            }
            Cmd::Select { id, from, to } => {
                if let Some(editor) = editor(&id) {
                    editor.update(cx, |editor, cx| editor.select(from, to, cx));
                }
            }
            Cmd::Mark { id, marks } => {
                if let Some(editor) = editor(&id) {
                    editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
                }
            }
            Cmd::FocusField(id) => self.focus_field(at, &id, window, cx),
            Cmd::Scroll(scroll) => {
                let page = screen.scroll.bounds().size.height * 0.5;
                match scroll {
                    Scroll::Up => screen.scroll_by(px(60.)),
                    Scroll::Down => screen.scroll_by(-px(60.)),
                    Scroll::PageUp => screen.scroll_by(page),
                    Scroll::PageDown => screen.scroll_by(-page),
                    Scroll::End => {
                        screen.scroll.scroll_to_bottom();
                        screen.ending = true;
                    }
                }
            }
            Cmd::Pick(pick) => self.pick(at, pick, window, cx),
            Cmd::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            Cmd::Check { id, tag, source } => {
                let (send, found) = futures::channel::oneshot::channel();
                crate::typeset::check((screen.slot, id.clone()), source, move |problems| drop(send.send(problems)));
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(problems) = found.await {
                        this.update_in(cx, |this, window, cx| this.tell(at, Msg::Checked { id, tag, problems }, window, cx)).ok();
                    }
                })
                .detach();
            }
            _ => {}
        }
    }

    /// The user's asked to pick something for its plugin: what they pick, it's told, and may use.
    fn pick(&mut self, at: Id, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let options = |files, directories| gpui::PathPromptOptions { files, directories, multiple: false, prompt: None };
        let home = std::env::home_dir().unwrap_or_default();
        let picked = match pick {
            Pick::File => cx.prompt_for_paths(options(true, false)),
            Pick::Folder => cx.prompt_for_paths(options(false, true)),
            Pick::New(name) => {
                let new = cx.prompt_for_new_path(&home, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let picked = new.await.ok().and_then(Result::ok).flatten();
                    this.update_in(cx, |this, window, cx| this.picked(at, picked, window, cx)).ok();
                })
                .detach();
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next());
            this.update_in(cx, |this, window, cx| this.picked(at, picked, window, cx)).ok();
        })
        .detach();
    }

    fn picked(&mut self, at: Id, picked: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.tree.picked(at, picked);
        self.flush(window, cx);
    }

    /// Tau quits and opens again from its app as it is now, the sessions `open` (by name, the
    /// one shown first) reopened. A moment first, for what's on its way to be saved.
    fn relaunch(&mut self, open: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            this.update_in(cx, |this, window, cx| {
                let relaunched = this.tree.keep_for_relaunch(&open).and_then(|()| tau_host::tree::relaunch().map_err(|e| e.to_string()));
                match relaunched {
                    Ok(()) => {
                        tau_host::jobs::kill_all();
                        cx.quit();
                    }
                    Err(why) => {
                        this.tree.say(format!("Couldn't relaunch: {why}."));
                        this.flush(window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}

/// What its plugin asks of an editor, answering `since`: moved past what's been typed since.
pub(super) fn rebased(screen: &Screen, cmd: Cmd, since: u64) -> Cmd {
    let moved = |id: &str, at| moved(screen, id, at, since);
    match cmd {
        Cmd::Edit { id, from, to, text } => Cmd::Edit { from: moved(&id, from), to: moved(&id, to), id, text },
        Cmd::Select { id, from, to } => Cmd::Select { from: moved(&id, from), to: moved(&id, to), id },
        Cmd::Mark { id, marks } => {
            let marks = marks.into_iter().map(|mark| Mark { from: moved(&id, mark.from), to: moved(&id, mark.to), ..mark }).collect();
            Cmd::Mark { id, marks }
        }
        cmd => cmd,
    }
}

/// `at` in editor `field`'s text as its plugin had it, where it is now.
fn moved(screen: &Screen, field: &str, at: usize, since: u64) -> usize {
    let typed = screen.unanswered.iter().filter(|(sent, id, _)| *sent > since && id == field).filter_map(|(.., changed)| changed.as_ref());
    typed.fold(at, |at, changed| changed.moved(at))
}

/// `from..to` of an editor's text became `len` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Changed {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) len: usize,
}

impl Changed {
    /// Where `at` is after it: in what was replaced, at its end.
    pub(super) fn moved(&self, at: usize) -> usize {
        if at <= self.from {
            at
        } else if at >= self.to {
            at + self.len - (self.to - self.from)
        } else {
            self.from + self.len
        }
    }
}

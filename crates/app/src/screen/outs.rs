//! What the tree hands out for the screen, done: what plugins ask of their fields, scrolling,
//! the clipboard; fields laid out, the shown session shown, the keys bound, tau relaunched.

use tau_protocol::{Cmd, Scroll};

use super::*;

impl Tau {
    /// What the tree has handed out, done, and what comes of that, till there's nothing.
    pub(crate) fn flush(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        loop {
            let outs = self.tree.take_out();
            if outs.is_empty() {
                break;
            }
            for out in outs {
                self.apply(out, window, cx);
            }
        }
        cx.notify();
    }

    /// `out`, done.
    pub(super) fn apply(&mut self, out: Out, window: &mut Window, cx: &mut Context<Self>) {
        match out {
            Out::Screen { at, since, cmd } => self.perform(at, since, cmd, window, cx),
            Out::Answered { at, told } => self.screen(at, cx).unanswered.retain(|(sent, _)| *sent > told),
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

    /// What its plugin asked of the screen, answering what it was told `since`.
    fn perform(&mut self, at: Id, since: u64, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) {
        let screen = self.screen(at, cx);
        match cmd {
            Cmd::SetField { id, text } => {
                // A line set as it was before what's been typed since: what's typed stands, and
                // its plugin's told it.
                let typed_in = screen.unanswered.iter().any(|(sent, field)| *sent > since && *field == id);
                if let Some(field) = screen.fields.get(&id).filter(|_| !typed_in) {
                    field.line.update(cx, |line, cx| line.set_text(text, cx));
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
            Cmd::Copy(text) => cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            _ => {}
        }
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

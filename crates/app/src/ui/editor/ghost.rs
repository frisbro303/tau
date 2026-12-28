//! What's likely typed next, shown grey after the cursor in code once typing pauses: Tab takes
//! it, typing what it says goes along it, anything else lets it go.

use std::time::Duration;

use gpui::Context;
use tau_protocol::{Color, Look, Mark, MarkStyle};

use super::Editor;

/// How long typing pauses before the model's asked.
const PAUSE: Duration = Duration::from_millis(350);

/// Whether what's after `at` on its line leaves room for more: nothing, or only what closes.
pub(super) fn room_after(text: &str, at: usize) -> bool {
    text[at..].split('\n').next().unwrap_or_default().chars().all(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | '"' | '\'' | '`' | ';' | ','))
}

/// `ghost` after `typed` was typed at what's now `at`: gone along, if it began with that.
pub(super) fn went_along(ghost: Option<(usize, String)>, typed: &str, at: usize) -> Option<(usize, String)> {
    let (from, said) = ghost?;
    let rest = said.strip_prefix(typed)?;
    (from + typed.len() == at && !rest.is_empty()).then(|| (at, rest.to_string()))
}

impl Editor {
    /// After `typed` was typed, where `ghost` was shown before: it goes along, or the model's
    /// asked anew once typing pauses.
    pub(super) fn ghost_after(&mut self, ghost: Option<(usize, String)>, typed: &str, cx: &mut Context<Self>) {
        let at = self.cursor();
        if let Some(along) = went_along(ghost, typed, at) {
            self.ghost = Some(along);
            return;
        }
        self.drop_ghost();
        let path = self.look.language.clone().filter(|path| path.starts_with('/'));
        let Some(path) = path.filter(|_| self.look.code && self.selected.is_empty() && self.marked.is_none() && room_after(&self.text, at)) else { return };
        if !tau_services::ghost::available() {
            return;
        }
        let asked = self.ghost_asked;
        self.ghost_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let Ok(Some((text, at))) = this.update(cx, |editor, _| (editor.ghost_asked == asked).then(|| (editor.text.clone(), editor.cursor()))) else {
                return;
            };
            let (send, answer) = futures::channel::oneshot::channel();
            let sent = text.clone();
            std::thread::spawn(move || {
                let _ = send.send(tau_services::ghost::complete(&path, &sent, at));
            });
            let Ok(Ok(said)) = answer.await else { return };
            this.update(cx, |editor, cx| {
                if editor.ghost_asked == asked && editor.cursor() == at && editor.text == text && !said.trim().is_empty() {
                    editor.ghost = Some((at, said));
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    pub(super) fn drop_ghost(&mut self) {
        self.ghost = None;
        self.ghost_asked += 1;
        self.ghost_task = None;
    }

    /// What's shown grey, taken.
    pub(super) fn take_ghost(&mut self, cx: &mut Context<Self>) -> bool {
        let at = self.cursor();
        let Some((from, said)) = self.ghost.take().filter(|(from, _)| *from == at) else { return false };
        self.drop_ghost();
        self.replace(from..from, &said, false, cx);
        true
    }

    /// The mark it's shown by, if it's shown.
    pub(super) fn ghost_mark(&self) -> Option<Mark> {
        let (at, said) = self.ghost.as_ref().filter(|(at, _)| *at == self.cursor() && *at <= self.text.len())?;
        Some(Mark { from: *at, to: *at, look: Look::Show { text: said.clone(), style: MarkStyle { color: Some(Color::Dim), ..MarkStyle::default() } } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_along_what_is_typed_and_wants_room_at_the_end_of_the_line() {
        assert_eq!(went_along(Some((3, "len()".into())), "l", 4), Some((4, "en()".into())));
        assert_eq!(went_along(Some((3, "len()".into())), "x", 4), None);
        assert_eq!(went_along(Some((3, "l".into())), "l", 4), None, "all typed: gone");
        assert!(room_after("foo(\n", 4) && room_after("foo()", 4) && !room_after("foo(bar)", 4));
    }
}

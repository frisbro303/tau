//! What's likely typed next in code, once typing pauses: `ghost.complete` asked, what it says
//! shown grey at the cursor (`Look::Ghost`). Tab takes it, typing what it says goes along it,
//! anything else lets it go.

use tau_protocol::{Look, Mark};
use tau_sdk::tasks::Task;

/// How long typing pauses before it's asked for.
pub const PAUSE: u64 = 350;
/// The keys that take it, and let it go, while it's shown.
pub const TAKE: &str = "tab";
pub const LET_GO: &str = "escape";

#[derive(Default)]
pub struct Ghost {
    /// Where it's shown, and what it says.
    pub shown: Option<(usize, String)>,
    /// It's being asked for: let go, it stops.
    pub asking: Option<Task>,
    /// There's nothing to ask: it isn't asked again.
    pub off: bool,
}

impl Ghost {
    /// `from..to` was replaced with `typed`: it goes along, if it began with that; if not, it's
    /// let go. Whether it's to be asked for anew, once typing pauses: after a character typed.
    pub fn typed(&mut self, from: usize, to: usize, typed: &str) -> bool {
        let along = (from == to).then(|| went_along(self.shown.take(), typed, from + typed.len())).flatten();
        if along.is_some() {
            self.shown = along;
            return false;
        }
        self.let_go();
        let mut chars = typed.chars();
        !self.off && from == to && chars.next().is_some() && chars.next().is_none()
    }

    pub fn let_go(&mut self) {
        self.shown = None;
        self.asking = None;
    }

    pub fn mark(&self) -> Option<Mark> {
        let (at, text) = self.shown.as_ref()?;
        Some(Mark { from: *at, to: *at, look: Look::Ghost { text: text.clone() } })
    }
}

/// Whether what's after `at` on its line leaves room for more: nothing, or only what closes.
pub fn room_after(text: &str, at: usize) -> bool {
    text.get(at..).is_some_and(|after| {
        after.split('\n').next().unwrap_or_default().chars().all(|c| c.is_whitespace() || matches!(c, ')' | ']' | '}' | '"' | '\'' | '`' | ';' | ','))
    })
}

/// `ghost` after `typed` was typed at what's now `at`: gone along, if it began with that.
fn went_along(ghost: Option<(usize, String)>, typed: &str, at: usize) -> Option<(usize, String)> {
    let (from, said) = ghost?;
    let rest = said.strip_prefix(typed)?;
    (from + typed.len() == at && !rest.is_empty()).then(|| (at, rest.to_string()))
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

    #[test]
    fn a_character_typed_asks_anew_and_anything_else_lets_it_go() {
        let mut ghost = Ghost::default();
        assert!(ghost.typed(3, 3, "l"));
        ghost.shown = Some((4, "en()".into()));
        assert!(!ghost.typed(4, 4, "e"), "going along, it isn't asked for");
        assert_eq!(ghost.shown, Some((5, "n()".into())));
        assert!(!ghost.typed(2, 5, ""), "a deletion lets it go");
        assert_eq!(ghost.shown, None);
        ghost.off = true;
        assert!(!ghost.typed(3, 3, "l"));
    }
}

pub mod calls;
mod cmd;
mod error;
mod draw;
mod manager;
mod msg;
mod plugin;
mod style;
mod ui;
mod view;

pub use calls::Call;
pub use cmd::*;
pub use error::{Error, ErrorKind};
pub use draw::*;
pub use manager::*;
pub use msg::*;
pub use plugin::*;
pub use style::*;
pub use ui::*;
pub use view::*;

// The protocol's version, "major.minor". A plugin is refused only when its major differs from
// tau's. Raise the major only for a breaking change: a variant or field renamed, removed, or
// given another type or meaning. Raise the minor for anything added.
//
// Rules for changing what's here:
// - Never rename or remove: add, and deprecate what's replaced.
// - A field added to a struct or variant gets #[serde(default)], so what's older still reads.
// - Both sides skip what they can't read: plugins a message, tau a command.
pub const PROTOCOL: &str = "5.0";

/// Who the chat's agent is told it is, and how it works, till the user writes their own in
/// [`PROMPT_FILE`].
pub const TAU_PROMPT: &str = "You are tau, a coding agent working on the user's machine, through tools: files_read, files_write, files_edit, and shell_bash.
- Look before you change: read files, use shell_bash for ls, rg, find, git.
- Use files_edit for targeted changes, files_write for new files or full rewrites.
- Be concise; show file paths clearly.
- Keep the session described with `describe`, a few words on what it's about: once that's clear, and again when it changes. Don't mention doing so.
";

/// The user's own [`TAU_PROMPT`]: in its place, from the next turn on, if it's there.
pub const PROMPT_FILE: &str = "~/.tau/prompt.md";

pub fn compatible(theirs: &str) -> bool {
    theirs.split('.').next() == PROTOCOL.split('.').next()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_plugin_is_refused_only_for_another_major() {
        assert!(super::compatible("5.0") && super::compatible("5.7") && super::compatible("5"));
        assert!(!super::compatible("4.1") && !super::compatible("6.0") && !super::compatible("0f1e2d3c4b5a6978"));
    }

    #[test]
    fn a_float_is_centred_and_no_wider_than_its_box() {
        let style = super::div().width(520).float(40).style;
        assert!(style.floats() && !style.grows());
        assert_eq!((style.margin.left, style.margin.right), (Some(super::Length::Auto), Some(super::Length::Auto)));
        assert_eq!(style.max_width, Some(super::Length::Percent(100.)));
        assert_eq!(style.fixed_width(), Some(520.));
    }
}

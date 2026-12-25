mod cmd;
mod draw;
mod manager;
mod msg;
mod plugin;
mod style;
mod ui;
mod view;

pub use cmd::*;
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
pub const PROTOCOL: &str = "2.0";

pub fn compatible(theirs: &str) -> bool {
    theirs.split('.').next() == PROTOCOL.split('.').next()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_plugin_is_refused_only_for_another_major() {
        assert!(super::compatible("2.0") && super::compatible("2.7") && super::compatible("2"));
        assert!(!super::compatible("1.3") && !super::compatible("3.0") && !super::compatible("0f1e2d3c4b5a6978"));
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

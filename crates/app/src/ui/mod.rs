//! Shared widgets.

pub mod list;
pub mod scrollbar;
pub mod text_field;

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

//! Shared widgets.

pub mod scrollbar;
pub mod text_field;

/// Where the char before byte `at` starts.
pub fn prev_char(text: &str, at: usize) -> usize {
    text[..at].char_indices().next_back().map_or(0, |(i, _)| i)
}

/// Where the char after the one at byte `at` starts.
pub fn next_char(text: &str, at: usize) -> usize {
    text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
}

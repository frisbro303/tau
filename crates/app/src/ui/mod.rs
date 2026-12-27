//! Shared widgets.

pub mod code;
pub mod dictate;
pub mod editor;
pub mod icons;
pub mod scrollbar;
pub mod text_field;

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word around `at`, or the run of spaces or of punctuation: what a double click takes.
pub fn word_at(text: &str, at: usize) -> std::ops::Range<usize> {
    let kind = |c: char| match c {
        c if is_word(c) => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let (before, after) = (text[..at].chars().next_back(), text[at..].chars().next());
    let Some(picked) = [after, before].into_iter().flatten().min_by_key(|&c| kind(c) != 0) else { return at..at };
    let same = |c: &char| kind(*c) == kind(picked);
    let back: usize = text[..at].chars().rev().take_while(same).map(char::len_utf8).sum();
    let on: usize = text[at..].chars().take_while(same).map(char::len_utf8).sum();
    at - back..at + on
}

/// Where the word before `at` starts.
pub fn word_start(text: &str, at: usize) -> usize {
    let before = text[..at].trim_end();
    before.rfind(|c: char| !is_word(c)).map_or(0, |i| i + 1).min(at)
}

/// Where the word after `at` ends.
pub fn word_end(text: &str, at: usize) -> usize {
    let skipped = at + (text[at..].len() - text[at..].trim_start().len());
    text[skipped..].find(|c: char| !is_word(c)).map_or(text.len(), |i| skipped + i)
}

/// Byte `offset` in `text`, in UTF-16 units: what the input method counts in.
pub fn to_utf16(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].chars().map(char::len_utf16).sum()
}

/// UTF-16 `offset` in `text`, in bytes.
pub fn from_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    for (ix, c) in text.char_indices() {
        if utf16 >= offset {
            return ix;
        }
        utf16 += c.len_utf16();
    }
    text.len()
}

//! Places in a text: as servers count them (lines from 0, UTF-16 units along) and as tau does
//! (byte offsets).

/// Where `line` (from 0) and `character` (UTF-16 units along it) are in `text`.
pub fn offset(text: &str, line: usize, character: usize) -> usize {
    let start = text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(text.len());
    let row = text[start..].split('\n').next().unwrap_or_default();
    let mut units = 0;
    let within = row.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > character
    });
    start + within.map_or(row.len(), |(ix, _)| ix)
}

/// `at`'s line (from 0), and how far along it in characters and in UTF-16 units.
pub fn place(text: &str, at: usize) -> (usize, usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let before = &text[..at];
    let start = before.rfind('\n').map_or(0, |ix| ix + 1);
    let along = &before[start..];
    (before.matches('\n').count(), along.chars().count(), along.chars().map(char::len_utf16).sum())
}

/// A server's range, in `text`: an empty one is the character at it.
pub fn range(text: &str, from: (usize, usize), to: (usize, usize)) -> (usize, usize) {
    let start = offset(text, from.0, from.1);
    let mut end = offset(text, to.0, to.1).max(start);
    if end == start {
        end = text[start..].chars().next().filter(|c| *c != '\n').map_or(start, |c| start + c.len_utf8());
    }
    (start, end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_place_is_found_in_the_text_and_back() {
        let text = "aé\nb😀c\n";
        assert_eq!(offset(text, 1, 3), 9);
        assert_eq!(place(text, 9), (1, 2, 3));
        assert_eq!(offset(text, 0, 99), 3);
        assert_eq!(offset(text, 9, 0), text.len());
        assert_eq!(place(text, 0), (0, 0, 0));
        assert_eq!(range(text, (1, 0), (1, 0)), (4, 5));
    }
}

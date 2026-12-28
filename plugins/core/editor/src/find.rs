use std::ops::Range;

use tau_protocol::{Color, Look, Mark, MarkStyle, Node, div, text};

pub const FIND: &str = "find";
pub const LINE: &str = "line";
pub const REPLACE: &str = "replace";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Find,
    Line,
}

pub struct Seek {
    pub kind: Kind,
    pub typed: String,
    pub current: Option<usize>,
    /// It replaces too: with this.
    pub replacing: Option<String>,
}

impl Seek {
    pub fn field(&self) -> &'static str {
        match self.kind {
            Kind::Find => FIND,
            Kind::Line => LINE,
        }
    }

    pub fn view(&self, found: &[Range<usize>]) -> Node {
        let (label, placeholder) = match self.kind {
            Kind::Find => ("Find", "Text to find…"),
            Kind::Line => ("Go to line", "line, or line:column"),
        };
        let count = match (self.kind, self.current, found.len()) {
            (Kind::Line, ..) => String::new(),
            (_, _, 0) if self.typed.is_empty() => String::new(),
            (_, _, 0) => "none".into(),
            (_, Some(ix), all) => format!("{} of {all}", ix + 1),
            (_, None, all) => format!("{all}"),
        };
        let keys = match self.kind {
            Kind::Find => "↵ ↓ next · ↑ last · Esc",
            Kind::Line => "↵ go · Esc",
        };
        let replace = self.replacing.as_ref().map(|_| {
            div()
                .row()
                .gap(10)
                .center()
                .child(text("Replace").color(Color::Accent))
                .child(div().grow().child(Node::Field { id: REPLACE.into(), placeholder: "Replace with…".into() }))
                .child(text("↵ one · ⌘↵ all").color(Color::Dim))
        });
        let find = div()
            .row()
            .gap(10)
            .center()
            .child(text(label).color(Color::Accent))
            .child(div().grow().child(Node::Field { id: self.field().into(), placeholder: placeholder.into() }))
            .child(text(count).color(Color::Muted))
            .child(text(keys).color(Color::Dim));
        div().gap(8).pad(12, 8).width(560).fill(Color::Surface).border(Color::Border).round(6).shadow().float(40).child(find).children(replace).into()
    }
}

pub fn found(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return vec![];
    }
    let exact = query.chars().any(char::is_uppercase);
    let (haystack, needle) = match exact {
        true => (text.to_string(), query.to_string()),
        false => (text.to_lowercase(), query.to_lowercase()),
    };
    if haystack.len() != text.len() {
        return text.match_indices(query).map(|(at, hit)| at..at + hit.len()).collect();
    }
    let mut out = vec![];
    let mut from = 0;
    while let Some(at) = haystack[from..].find(&needle) {
        let start = from + at;
        out.push(start..start + needle.len());
        from = start + needle.len().max(1);
        while from < haystack.len() && !haystack.is_char_boundary(from) {
            from += 1;
        }
    }
    out
}

pub fn first_from(found: &[Range<usize>], at: usize) -> Option<usize> {
    (!found.is_empty()).then(|| found.iter().position(|hit| hit.start >= at).unwrap_or(0))
}

pub fn step(found: &[Range<usize>], current: Option<usize>, forward: bool) -> Option<usize> {
    let count = found.len();
    match (count, current) {
        (0, _) => None,
        (_, None) => Some(if forward { 0 } else { count - 1 }),
        (_, Some(ix)) if forward => Some((ix + 1) % count),
        (_, Some(ix)) => Some((ix + count - 1) % count),
    }
}

pub fn marks(found: &[Range<usize>], current: Option<usize>) -> Vec<Mark> {
    found
        .iter()
        .enumerate()
        .map(|(ix, hit)| {
            let fill = if Some(ix) == current { Color::Accent } else { Color::Warning };
            Mark { from: hit.start, to: hit.end, look: Look::Style(MarkStyle { fill: Some(fill), ..MarkStyle::default() }) }
        })
        .collect()
}

pub fn place(text: &str, typed: &str) -> Option<usize> {
    let (line, column) = typed.trim().split_once(':').map_or((typed.trim(), None), |(line, column)| (line, Some(column)));
    let line: usize = line.trim().parse().ok().filter(|line| *line > 0)?;
    let column: usize = column.and_then(|column| column.trim().parse().ok()).unwrap_or(1).max(1);
    let start = match line {
        1 => 0,
        _ => text.match_indices('\n').nth(line - 2).map_or(text.len(), |(at, _)| at + 1),
    };
    let end = text[start..].find('\n').map_or(text.len(), |at| start + at);
    let within = text[start..end].char_indices().nth(column - 1).map_or(end - start, |(at, _)| at);
    Some(start + within)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowercase_finds_any_case_and_a_capital_only_itself() {
        assert_eq!(found("Foo foo FOO", "foo"), [0..3, 4..7, 8..11]);
        assert_eq!(found("Foo foo FOO", "Foo"), vec![0..3]);
        assert_eq!(found("aaaa", "aa"), [0..2, 2..4]);
        assert!(found("x", "").is_empty());
        assert_eq!(found("ÄÖ äö", "äö"), [0..4, 5..9]);
    }

    #[test]
    fn the_next_and_last_wrap_round() {
        let hits = [0..1, 5..6, 9..10];
        assert_eq!(first_from(&hits, 6), Some(2));
        assert_eq!(first_from(&hits, 10), Some(0));
        assert_eq!(step(&hits, Some(2), true), Some(0));
        assert_eq!(step(&hits, Some(0), false), Some(2));
    }

    #[test]
    fn a_line_and_column_is_a_place_in_the_text() {
        let text = "one\ntwo\nthree";
        assert_eq!(place(text, "1"), Some(0));
        assert_eq!(place(text, "2"), Some(4));
        assert_eq!(place(text, "3:3"), Some(10));
        assert_eq!(place(text, "3:99"), Some(13));
        assert_eq!(place(text, "9"), Some(13));
        assert_eq!(place(text, "x"), None);
    }
}

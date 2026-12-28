//! What code's keys do to the text: lines indented and dedented as a block, commented and
//! uncommented, brackets and quotes closed as they're opened, and a new line between braces
//! opened up. Each is a [`Change`]: a range of the text, what's there instead, and what's
//! selected after.

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub text: String,
    pub selected: Range<usize>,
}

/// One step of indent, as the text has it: a tab, or the fewest spaces a line's indented by.
pub fn unit(text: &str, code: bool) -> String {
    let indents = text.lines().filter(|line| !line.trim().is_empty()).map(|line| &line[..line.len() - line.trim_start().len()]);
    let (mut tabs, mut fewest) = (0, usize::MAX);
    for indent in indents {
        if indent.starts_with('\t') {
            tabs += 1;
        } else if !indent.is_empty() {
            fewest = fewest.min(indent.len());
        }
    }
    match (tabs, fewest) {
        (tabs, _) if tabs > 0 && fewest == usize::MAX => "\t".into(),
        (_, fewest) if (2..=8).contains(&fewest) => " ".repeat(fewest),
        _ if code => "    ".into(),
        _ => "  ".into(),
    }
}

/// The lines `selected` touches: from the start of its first to the end of its last.
fn lines(text: &str, selected: &Range<usize>) -> Range<usize> {
    let start = text[..selected.start].rfind('\n').map_or(0, |i| i + 1);
    let last = if selected.end > selected.start && text[..selected.end].ends_with('\n') { selected.end - 1 } else { selected.end };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
    start..end.max(start)
}

/// Each line of a block, changed by `each`; the selection kept over the same lines.
fn per_line(text: &str, selected: &Range<usize>, each: impl Fn(&str) -> String) -> Change {
    let block = lines(text, selected);
    let changed: Vec<String> = text[block.clone()].split('\n').map(each).collect();
    let changed = changed.join("\n");
    let selected = match selected.is_empty() {
        true => {
            let along = selected.start - block.start;
            let line_was = text[block.clone()].len() as isize;
            let shift = changed.len() as isize - line_was;
            let at = (block.start as isize + along as isize + shift).clamp(block.start as isize, (block.start + changed.len()) as isize) as usize;
            at..at
        }
        false => block.start..block.start + changed.len(),
    };
    Change { range: block, text: changed, selected }
}

/// A selection over more than a line, indented a step.
pub fn indent(text: &str, selected: &Range<usize>, unit: &str) -> Option<Change> {
    text[selected.clone()]
        .contains('\n')
        .then(|| per_line(text, selected, |line| if line.trim().is_empty() { line.to_string() } else { format!("{unit}{line}") }))
}

/// The lines the selection touches, or the cursor's, dedented a step where they can be.
pub fn dedent(text: &str, selected: &Range<usize>, unit: &str) -> Option<Change> {
    let width = if unit == "\t" { 1 } else { unit.len() };
    let change = per_line(text, selected, |line| {
        if let Some(rest) = line.strip_prefix('\t') {
            return rest.to_string();
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        line[spaces.min(width)..].to_string()
    });
    (change.text != text[change.range.clone()]).then_some(change)
}

/// What a line comment begins with in the language of `path`.
pub fn comment_prefix(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "py" | "sh" | "bash" | "zsh" | "toml" | "yaml" | "yml" | "rb" | "r" | "jl" | "pl" | "nix" | "cmake" | "mk" | "dockerfile" | "conf" => "#",
        "lua" | "sql" | "hs" | "elm" | "ada" => "--",
        "tex" | "sty" | "m" | "erl" => "%",
        "lisp" | "el" | "clj" | "scm" | "rkt" | "ini" | "asm" | "s" => ";",
        "vim" => "\"",
        _ => "//",
    }
}

/// The lines the selection touches commented, at their least indent; or, all commented already,
/// uncommented.
pub fn comment(text: &str, selected: &Range<usize>, prefix: &str) -> Change {
    let block = lines(text, selected);
    let filled: Vec<&str> = text[block].split('\n').filter(|line| !line.trim().is_empty()).collect();
    let commented = !filled.is_empty() && filled.iter().all(|line| line.trim_start().starts_with(prefix));
    let least = filled.iter().map(|line| line.len() - line.trim_start().len()).min().unwrap_or(0);
    let mut change = per_line(text, selected, |line| {
        if line.trim().is_empty() {
            return line.to_string();
        }
        let indent = line.len() - line.trim_start().len();
        match commented {
            true => {
                let rest = &line[indent + prefix.len()..];
                format!("{}{}", &line[..indent], rest.strip_prefix(' ').unwrap_or(rest))
            }
            false => format!("{}{prefix} {}", &line[..least], &line[least..]),
        }
    });
    if selected.is_empty() {
        let along = selected.start as isize + (change.text.len() as isize - (change.range.end - change.range.start) as isize);
        let at = along.clamp(change.range.start as isize, (change.range.start + change.text.len()) as isize) as usize;
        change.selected = at..at;
    }
    change
}

fn closer(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '"' | '\'' | '`' => Some(open),
        _ => None,
    }
}

/// A character typed in code: an opening bracket or quote closed with it (around the selection,
/// if there is one), or a closing one already there stepped over.
pub fn typed(text: &str, selected: &Range<usize>, c: char, path: &str) -> Option<Change> {
    let next = text[selected.end..].chars().next();
    let prev = text[..selected.start].chars().next_back();
    let quote = matches!(c, '"' | '\'' | '`');
    if selected.is_empty() && matches!(c, ')' | ']' | '}' | '"' | '\'' | '`') && next == Some(c) {
        let at = selected.end + c.len_utf8();
        return Some(Change { range: selected.clone(), text: String::new(), selected: at..at });
    }
    let close = closer(c)?;
    let rust = path.ends_with(".rs");
    if c == '\'' && (rust || prev.is_some_and(char::is_alphanumeric)) {
        return None;
    }
    if !selected.is_empty() {
        let inner = &text[selected.clone()];
        let wrapped = format!("{c}{inner}{close}");
        let start = selected.start + c.len_utf8();
        return Some(Change { range: selected.clone(), text: wrapped, selected: start..start + inner.len() });
    }
    let free = next.is_none_or(|n| n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';' | ':'));
    if !free || (quote && prev.is_some_and(|p| p.is_alphanumeric() || p == c)) {
        return None;
    }
    let at = selected.start + c.len_utf8();
    Some(Change { range: selected.clone(), text: format!("{c}{close}"), selected: at..at })
}

/// Backspace between an empty pair: both go.
pub fn backspace(text: &str, selected: &Range<usize>) -> Option<Change> {
    if !selected.is_empty() {
        return None;
    }
    let at = selected.start;
    let prev = text[..at].chars().next_back()?;
    let next = text[at..].chars().next()?;
    (closer(prev) == Some(next)).then(|| {
        let from = at - prev.len_utf8();
        Change { range: from..at + next.len_utf8(), text: String::new(), selected: from..from }
    })
}

/// A new line, as indented as the one it's on; between braces, opened up, a step in, the
/// closing one on a line of its own.
pub fn newline(text: &str, selected: &Range<usize>, unit: &str) -> Change {
    let start = text[..selected.start].rfind('\n').map_or(0, |i| i + 1);
    let indent: String = text[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let prev = text[..selected.start].trim_end_matches([' ', '\t']).chars().next_back();
    let next = text[selected.end..].chars().next();
    let between = matches!((prev, next), (Some('{'), Some('}')) | (Some('('), Some(')')) | (Some('['), Some(']')));
    let opens = matches!(prev, Some('{' | '(' | '[' | ':')) && !text[start..selected.start].trim_start().starts_with("//");
    let inside = format!("\n{indent}{}", if opens { unit } else { "" });
    let text = match between {
        true => format!("{inside}\n{indent}"),
        false => inside.clone(),
    };
    let at = selected.start + inside.len();
    Change { range: selected.clone(), text, selected: at..at }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(text: &str, change: &Change) -> String {
        format!("{}{}{}", &text[..change.range.start], change.text, &text[change.range.end..])
    }

    #[test]
    fn the_unit_is_the_files_own() {
        assert_eq!(unit("fn a() {\n  b\n    c\n}", true), "  ");
        assert_eq!(unit("x\n\ty\n", true), "\t");
        assert_eq!(unit("x\n", true), "    ");
        assert_eq!(unit("x\n", false), "  ");
    }

    #[test]
    fn a_block_indents_and_dedents_as_one() {
        let text = "a\nb\n\nc\n";
        let change = indent(text, &(0..6), "  ").unwrap();
        assert_eq!(apply(text, &change), "  a\n  b\n\n  c\n");
        assert_eq!(change.selected, 0..12);
        assert!(indent(text, &(0..1), "  ").is_none(), "within a line, Tab types");
        let back = dedent("    a\n  b\nc", &(0..9), "    ").unwrap();
        assert_eq!(apply("    a\n  b\nc", &back), "a\nb\nc");
        let cursor = dedent("    abc", &(6..6), "    ").unwrap();
        assert_eq!((apply("    abc", &cursor), cursor.selected), ("abc".into(), 2..2));
        assert!(dedent("abc", &(1..1), "    ").is_none());
    }

    #[test]
    fn lines_comment_at_their_least_indent_and_uncomment() {
        let text = "fn a() {\n    b();\n\n    c();\n}";
        let on = comment(text, &(9..27), "//");
        assert_eq!(apply(text, &on), "fn a() {\n    // b();\n\n    // c();\n}");
        let commented = apply(text, &on);
        let off = comment(&commented, &on.selected, "//");
        assert_eq!(apply(&commented, &off), text);
        assert_eq!(comment_prefix("/a/b.py"), "#");
        assert_eq!(comment_prefix("/a/b.rs"), "//");
        let cursor = comment("x = 1", &(2..2), "#");
        assert_eq!((apply("x = 1", &cursor), cursor.selected), ("# x = 1".into(), 4..4));
    }

    #[test]
    fn brackets_and_quotes_close_and_are_stepped_over() {
        let open = typed("f", &(1..1), '(', "a.rs").unwrap();
        assert_eq!((apply("f", &open), open.selected), ("f()".into(), 2..2));
        let over = typed("f()", &(2..2), ')', "a.rs").unwrap();
        assert_eq!((apply("f()", &over), over.selected), ("f()".into(), 3..3));
        assert!(typed("fx", &(1..1), '(', "a.rs").is_none(), "not before a word");
        assert!(typed("don", &(3..3), '\'', "a.py").is_none(), "an apostrophe");
        assert!(typed("&", &(1..1), '\'', "a.rs").is_none(), "a lifetime");
        let wrap = typed("a b", &(2..3), '[', "a.py").unwrap();
        assert_eq!((apply("a b", &wrap), wrap.selected), ("a [b]".into(), 3..4));
        let gone = backspace("f()", &(2..2)).unwrap();
        assert_eq!(apply("f()", &gone), "f");
    }

    #[test]
    fn a_new_line_between_braces_opens_them_up() {
        let text = "fn a() {}";
        let change = newline(text, &(8..8), "    ");
        assert_eq!(apply(text, &change), "fn a() {\n    \n}");
        assert_eq!(change.selected, 13..13);
        let plain = newline("    x", &(5..5), "    ");
        assert_eq!(apply("    x", &plain), "    x\n    ");
    }
}

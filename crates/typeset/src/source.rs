pub fn headings(text: &str) -> String {
    let mut fenced = false;
    text.split_inclusive('\n')
        .map(|line| {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
            }
            let hashes = line.len() - line.trim_start_matches('#').len();
            let rest = &line[hashes..];
            match !fenced && (1..=6).contains(&hashes) && rest.starts_with(' ') && !rest.trim().is_empty() {
                true => format!("{}{rest}", "=".repeat(hashes)),
                false => line.to_string(),
            }
        })
        .collect()
}

pub(crate) fn numbered(texts: &[&str]) -> Vec<String> {
    let item = |line: &str| -> Option<Option<usize>> {
        if line.starts_with("+ ") || line == "+" {
            return Some(None);
        }
        let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        (digits > 0 && line[digits..].starts_with(". ")).then(|| line[..digits].parse().ok())
    };
    let mut count = 0;
    texts
        .iter()
        .map(|text| {
            let first = text.lines().next().unwrap_or("");
            let goes_on = item(first).is_some() || first.starts_with([' ', '\t']);
            if !goes_on {
                count = 0;
            }
            let before = if count > 0 && item(first) == Some(None) { format!("#set enum(start: {})\n", count + 1) } else { String::new() };
            for line in text.lines() {
                match item(line) {
                    Some(Some(n)) => count = n,
                    Some(None) => count += 1,
                    None if !line.starts_with([' ', '\t']) && !line.trim().is_empty() => count = 0,
                    None => {}
                }
            }
            before
        })
        .collect()
}

/// What the blocks before each import, which it has too: a package's, say, for a figure.
pub(crate) fn imported(texts: &[&str]) -> Vec<String> {
    let mut imports = String::new();
    texts
        .iter()
        .map(|text| {
            let before = imports.clone();
            for line in text.lines().filter(|line| line.starts_with("#import ")) {
                imports.push_str(line);
                imports.push('\n');
            }
            before
        })
        .collect()
}

/// Where `source`'s blocks are: what's between blank lines, but a code fence whole, and
/// so is anything else Typst reads as one (a `#quote[…]` of two paragraphs, say).
pub fn blocks(source: &str) -> Vec<std::ops::Range<usize>> {
    // What Typst reads as whole. Not what's broken: an unclosed `$` would take the rest with it.
    let mut end = 0;
    let whole: Vec<std::ops::Range<usize>> = typst::syntax::parse(source)
        .children()
        .filter_map(|node| {
            let from = end;
            end += node.len();
            (!node.diagnosis().errors).then_some(from..end)
        })
        // The blank lines between paragraphs are nodes themselves: those are where to cut.
        .filter(|r| !source[r.clone()].trim().is_empty())
        .collect();
    let mut out = vec![];
    let (mut start, mut fence, mut at) = (None::<usize>, false, 0);
    for line in source.split_inclusive('\n') {
        let blank = line.trim().is_empty();
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let inside = whole.iter().any(|r| r.start < at && at + line.len() < r.end);
        match (blank && !fence && !inside, start) {
            (true, Some(from)) => {
                out.push(from..at);
                start = None;
            }
            (false, None) => start = Some(at),
            _ => {}
        }
        at += line.len();
    }
    if let Some(from) = start {
        out.push(from..source.len());
    }
    // Without the newline that ends it.
    out.into_iter().map(|r| r.start..r.start + source[r].trim_end().len()).filter(|r| !r.is_empty()).collect()
}

/// `source` cut off mid-reply, with what's open closed, so it compiles as far as it goes:
/// raw text, math, strong and emphasis, brackets and strings, closed innermost first.
pub fn repair(source: &str) -> String {
    let mut out = source.to_string();
    for open in still_open(source).iter().rev() {
        open.close(&mut out);
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Open {
    Raw(usize),
    Math,
    Strong,
    Emph,
    Bracket(char),
    Str,
}

impl Open {
    fn close(self, out: &mut String) {
        match self {
            Open::Raw(n) if n >= 3 => out.push_str(&format!("\n{}", "`".repeat(n))),
            Open::Raw(n) => out.push_str(&"`".repeat(n)),
            Open::Math => out.push('$'),
            Open::Strong => out.push('*'),
            Open::Emph => out.push('_'),
            Open::Bracket('(') => out.push(')'),
            Open::Bracket('[') => out.push(']'),
            Open::Bracket(_) => out.push('}'),
            Open::Str => out.push('"'),
        }
    }
}

fn still_open(source: &str) -> Vec<Open> {
    let mut open: Vec<Open> = vec![];
    let chars: Vec<char> = source.chars().collect();
    let in_code = |open: &[Open]| open.iter().any(|o| matches!(o, Open::Bracket('(') | Open::Bracket('{')));
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match open.last().copied() {
            Some(Open::Raw(n)) => {
                let run = chars[i..].iter().take_while(|&&c| c == '`').count();
                if run >= n && run > 0 {
                    open.pop();
                }
                i += run.max(1);
                continue;
            }
            Some(Open::Str) => {
                match c {
                    '\\' => i += 1,
                    '"' => drop(open.pop()),
                    _ => {}
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let math = open.last() == Some(&Open::Math);
        match c {
            '\\' => i += 1,
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '`' if !math => {
                let run = chars[i..].iter().take_while(|&&c| c == '`').count();
                open.push(Open::Raw(run));
                i += run;
                continue;
            }
            '"' if math || in_code(&open) => open.push(Open::Str),
            '$' if math => drop(open.pop()),
            '$' => open.push(Open::Math),
            '*' | '_' if !math && !in_code(&open) => {
                let kind = if c == '*' { Open::Strong } else { Open::Emph };
                if open.last() == Some(&kind) {
                    open.pop();
                } else {
                    open.push(kind);
                }
            }
            '(' | '[' | '{' => open.push(Open::Bracket(c)),
            ')' | ']' | '}' => {
                let opener = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if open.last() == Some(&Open::Bracket(opener)) {
                    open.pop();
                }
            }
            _ => {}
        }
        i += 1;
    }
    open
}

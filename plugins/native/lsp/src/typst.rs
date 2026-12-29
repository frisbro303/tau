//! A hover's Markdown, as the Typst tau shows it in.

/// A hover's Markdown as Typst: code blocks as raw code, rules as lines, `code` inline, and
/// the rest as text.
pub fn typst(markdown: &str) -> String {
    let mut out = Vec::new();
    let mut lines = markdown.lines().peekable();
    let mut paragraph: Vec<String> = Vec::new();
    let flush = |paragraph: &mut Vec<String>, out: &mut Vec<String>| {
        if !paragraph.is_empty() {
            out.push(inline(&paragraph.join(" ")));
            paragraph.clear();
        }
    };
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(lang) = trimmed.strip_prefix("```") {
            flush(&mut paragraph, &mut out);
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with("```") {
                    break;
                }
                code.push(line);
            }
            let lang = lang.trim();
            let lang = if lang.is_empty() { String::new() } else { format!("lang: {}, ", string(lang)) };
            out.push(format!("#raw(block: true, {lang}{})", string(code.join("\n").trim_end())));
        } else if trimmed.chars().all(|c| c == '-' || c == '_' || c == '*') && trimmed.len() >= 3 {
            flush(&mut paragraph, &mut out);
            out.push("#line(length: 100%, stroke: 0.5pt + tau-theme.border)".into());
        } else if trimmed.is_empty() {
            flush(&mut paragraph, &mut out);
        } else if let Some(heading) = trimmed.strip_prefix('#').map(|h| h.trim_start_matches('#').trim()) {
            flush(&mut paragraph, &mut out);
            out.push(format!("#strong({})", string(heading)));
        } else {
            paragraph.push(trimmed.to_string());
        }
    }
    flush(&mut paragraph, &mut out);
    format!("#set par(spacing: 0.8em)\n#set text(size: 0.93em)\n{}", out.join("\n\n"))
}

/// A line of Markdown text: its `code` raw, its links their text, the rest as it says.
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut plain = String::new();
    let mut rest = text;
    let push_plain = |plain: &mut String, out: &mut String| {
        if !plain.is_empty() {
            out.push_str(&format!("#{}", string(plain)));
            plain.clear();
        }
    };
    while let Some(c) = rest.chars().next() {
        if c == '`'
            && let Some(end) = rest[1..].find('`')
        {
            push_plain(&mut plain, &mut out);
            out.push_str(&format!("#raw({})", string(&rest[1..1 + end])));
            rest = &rest[end + 2..];
        } else if c == '['
            && let Some(close) = rest.find("](")
            && let Some(end) = rest[close..].find(')')
        {
            plain.push_str(&rest[1..close].replace('`', ""));
            rest = &rest[close + end + 1..];
        } else if c == '\\' && rest[1..].starts_with(|c: char| c.is_ascii_punctuation()) {
            plain.push(rest[1..].chars().next().unwrap_or('\\'));
            rest = &rest[2..];
        } else if c == '*' || (c == '_' && (rest[1..].starts_with('_') || plain.ends_with(' ') || plain.is_empty())) {
            rest = &rest[c.len_utf8()..];
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    push_plain(&mut plain, &mut out);
    out
}

fn string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            '\t' => out.push_str("    "),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hovers_markdown_is_typst() {
        let said = typst("```rust\ntau::lsp\n```\n\n```rust\nfn f(x: &str)\n```\n\n---\n\nWhat `x` *is*, see [`g`](https://g).\nMore.");
        assert!(said.contains(r#"#raw(block: true, lang: "rust", "fn f(x: &str)")"#), "{said}");
        assert!(said.contains("#line(length: 100%"));
        assert!(said.contains(r##"#"What "#raw("x")#" is, see g. More.""##), "{said}");
        assert_eq!(inline("a_b \\* c"), r##"#"a_b * c""##);
    }
}

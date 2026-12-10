//! Typst for what isn't a reply: a tool's command and output, and a file's diff, each typeset
//! whole, in the theme's colors (`tau-theme.dim` and so on).

/// `text` as code: in `lang`'s colors, or all in `color`.
pub fn code(text: &str, lang: Option<&str>, color: &str) -> String {
    let quoted = string(text.trim_end());
    match lang {
        Some(lang) => format!("#raw(block: true, lang: {}, {quoted})", string(lang)),
        None => format!("#set raw(theme: none)\n#text(fill: tau-theme.{color}, raw(block: true, {quoted}))"),
    }
}

pub fn headed(name: &str, body: &str) -> String {
    format!("#grid(columns: (auto, 1fr), column-gutter: 8pt, text(fill: tau-theme.foreground, weight: \"bold\", raw({})), [{body}])", string(name))
}

pub fn plain(text: &str) -> String {
    format!(
        "#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#{}",
        string(text.trim_end())
    )
}

/// A unified diff: each line on the color of what happened to it, marked.
pub fn diff(diff: &str, lang: Option<&str>) -> String {
    let (mut marks, mut code) = (String::new(), Vec::new());
    for line in diff.lines() {
        let (mark, text) = match line.chars().next() {
            Some('@') => ("@", "⋯"),
            Some(mark @ ('+' | '-')) => (if mark == '+' { "+" } else { "-" }, &line[1..]),
            Some(' ') => (" ", &line[1..]),
            _ => (" ", line),
        };
        marks.push_str(&format!("\"{mark}\", "));
        code.push(text);
    }
    let lang = lang.map(|lang| format!("lang: {}, ", string(lang))).unwrap_or_default();
    format!(
        "#let marks = ({marks})\n\
         #let band(mark) = if mark == \"+\" {{ tau-theme.passed }} else if mark == \"-\" {{ tau-theme.failed }} else {{ none }}\n\
         #let sign(mark) = text(fill: tau-theme.dim, if mark == \"@\" {{ \" \" }} else {{ mark }})\n\
         #show raw.where(block: true): it => grid(\n\
         columns: (1.3em, 1fr), inset: (y: 0.2em), fill: (_, y) => band(marks.at(y, default: \" \")),\n\
         ..it.lines.map(line => (sign(marks.at(line.number - 1, default: \" \")), line)).flatten(),\n\
         )\n\
         #raw(block: true, {lang}{code})",
        code = string(&code.join("\n")),
    )
}

pub fn picture(path: &str) -> String {
    format!(
        "#let shown = image({})\n\
         #layout(room => {{ let natural = measure(shown); let tall = natural.height / natural.width; \
         image({0}, width: calc.min(room.width, natural.width, {PICTURE_HEIGHT}pt / tall)) }})",
        string(path)
    )
}

const PICTURE_HEIGHT: u32 = 360;

/// `text` as a Typst string literal.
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
    fn code_is_quoted_whole_and_a_diff_marked_by_line() {
        assert_eq!(code("say \"hi\"\tnow\n", Some("bash"), "accent"), r#"#raw(block: true, lang: "bash", "say \"hi\"    now")"#);
        assert!(code("#x $", None, "dim").ends_with(r##"#text(fill: tau-theme.dim, raw(block: true, "#x $"))"##));
        let diff = diff("@@ -1 +1 @@\n-a\n+b\n c", Some("rs"));
        assert!(diff.starts_with(r#"#let marks = ("@", "-", "+", " ", )"#));
        assert!(diff.ends_with(r#"#raw(block: true, lang: "rs", "⋯\na\nb\nc")"#));
    }
}

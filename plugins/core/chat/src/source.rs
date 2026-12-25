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

/// `text` as [`code`], each word of `links` in it a link pressing what it's paired with.
pub fn linked(text: &str, lang: Option<&str>, color: &str, links: &[(String, String)]) -> String {
    let rules: String = links
        .iter()
        .filter(|(word, _)| !word.trim().is_empty())
        .map(|(word, what)| format!("#show {}: it => link({}, it)\n", string(word), string(&format!("{PRESS}{what}"))))
        .collect();
    format!("{rules}{}", code(text, lang, color))
}

const PRESS: &str = "tau-press:";

pub fn headed(name: &str, body: &str) -> String {
    format!("#grid(columns: (auto, 1fr), column-gutter: 8pt, text(fill: tau-theme.foreground, weight: \"bold\", raw({})), [{body}])", string(name))
}

pub fn plain(text: &str) -> String {
    format!("#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#{}", string(text.trim_end()))
}

const ANCHOR: &str = "tau-code:";

/// What links each line of code to its line in file `path` (the app asks the file's language
/// server what a word in it is), or nothing, with no file.
fn anchored(path: Option<&str>) -> String {
    match path {
        Some(path) => format!(
            "#let file = {}\n\
             #let at(n, line) = if n == none {{ line }} else {{ link(\"{ANCHOR}\" + str(n) + \":\" + file, line) }}\n\
             #show link: set text(fill: tau-theme.foreground)\n",
            string(path),
        ),
        None => "#let at(n, line) = line\n".into(),
    }
}

/// `text`, lines `first`.. of file `path`, as code all in `color`, each line linked to the file's.
pub fn file_lines(text: &str, color: &str, path: &str, first: usize, lang: Option<&str>) -> String {
    let quoted = string(text.trim_end());
    let body = match lang {
        Some(lang) => format!("#raw(block: true, lang: {}, {quoted})", string(lang)),
        None => format!("#set raw(theme: none)\n#text(fill: tau-theme.{color}, raw(block: true, {quoted}))"),
    };
    format!(
        "{anchored}\
         #let first = {first}\n\
         #show raw.line: line => at(first + line.number - 1, line)\n\
         {body}",
        anchored = anchored(Some(path)),
    )
}

/// A unified diff: each line on the color of what happened to it, marked; with `path`, the
/// lines the file has linked to it.
pub fn diff(diff: &str, lang: Option<&str>, path: Option<&str>) -> String {
    let (mut marks, mut code, mut numbers) = (String::new(), Vec::new(), String::new());
    let mut new = None;
    for line in diff.lines() {
        let (mark, text) = match line.chars().next() {
            Some('@') => ("@", "⋯"),
            Some(mark @ ('+' | '-')) => (if mark == '+' { "+" } else { "-" }, &line[1..]),
            Some(' ') => (" ", &line[1..]),
            _ => (" ", line),
        };
        if mark == "@" {
            new = hunk_start(line);
        }
        let number = match (mark, new) {
            (" " | "+", Some(n)) => {
                new = Some(n + 1);
                n.to_string()
            }
            _ => "none".into(),
        };
        numbers.push_str(&format!("{number}, "));
        marks.push_str(&format!("\"{mark}\", "));
        code.push(text);
    }
    let lang = lang.map(|lang| format!("lang: {}, ", string(lang))).unwrap_or_default();
    format!(
        "{anchored}\
         #let marks = ({marks})\n\
         #let numbers = ({numbers})\n\
         #let band(mark) = if mark == \"+\" {{ tau-theme.passed }} else if mark == \"-\" {{ tau-theme.failed }} else {{ none }}\n\
         #let sign(mark) = text(fill: tau-theme.dim, if mark == \"@\" {{ \" \" }} else {{ mark }})\n\
         #show raw.where(block: true): it => grid(\n\
         columns: (1.3em, 1fr), inset: (y: 0.2em), fill: (_, y) => band(marks.at(y, default: \" \")),\n\
         ..it.lines.map(line => (sign(marks.at(line.number - 1, default: \" \")), at(numbers.at(line.number - 1, default: none), line))).flatten(),\n\
         )\n\
         #raw(block: true, {lang}{code})",
        anchored = anchored(path),
        code = string(&code.join("\n")),
    )
}

fn hunk_start(header: &str) -> Option<usize> {
    let new = header.split_whitespace().find(|part| part.starts_with('+'))?;
    new[1..].split(',').next()?.parse().ok()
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
pub fn choices(names: &[&str], picked: Option<usize>, more: usize) -> String {
    let mut parts: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(ix, name)| match picked == Some(ix) {
            true => {
                format!("#box(fill: tau-theme.user, inset: (x: 3pt), outset: (y: 2pt), radius: 2pt, text(fill: tau-theme.foreground, raw({})))", string(name))
            }
            false => format!("#text(fill: tau-theme.muted, raw({}))", string(name)),
        })
        .collect();
    if more > 0 {
        parts.push(format!("#text(fill: tau-theme.dim)[… {more} more]"));
    }
    format!("#set par(leading: 0.6em)\n{}", parts.join(" #h(1.2em) "))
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
    fn code_is_quoted_whole_and_a_diff_marked_by_line() {
        assert_eq!(code("say \"hi\"\tnow\n", Some("bash"), "accent"), r#"#raw(block: true, lang: "bash", "say \"hi\"    now")"#);
        assert!(code("#x $", None, "dim").ends_with(r##"#text(fill: tau-theme.dim, raw(block: true, "#x $"))"##));
        let diff = diff("@@ -1 +1 @@\n-a\n+b\n c", Some("rs"), None);
        assert!(diff.starts_with(r#"#let at(n, line) = line"#) && diff.contains(r#"#let marks = ("@", "-", "+", " ", )"#));
        assert!(!diff.contains("link("));
        let linked = super::diff("@@ -3,2 +10,3 @@\n a\n-b\n+c\n d", Some("rs"), Some("/p/a.rs"));
        assert!(linked.contains("#let numbers = (none, 10, none, 11, 12, )") && linked.contains("link("), "{linked}");
        let read = file_lines("x\ny\n", "muted", "/p/a.rs", 40, None);
        assert!(file_lines("x\n", "muted", "/p/a.rs", 1, Some("rs")).ends_with(r#"#raw(block: true, lang: "rs", "x")"#));
        assert!(read.contains("#let first = 40") && read.ends_with(r#"raw(block: true, "x\ny"))"#), "{read}");
        assert!(!read.contains("stack("));
        let opened = super::linked("cat src/a.rs", Some("bash"), "accent", &[("src/a.rs".into(), "open:3:0".into())]);
        assert!(opened.starts_with(r#"#show "src/a.rs": it => link("tau-press:open:3:0", it)"#), "{opened}");
        assert!(diff.ends_with(r#"#raw(block: true, lang: "rs", "⋯\na\nb\nc")"#));
    }
}

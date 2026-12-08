pub fn numbered(code: &str, first: usize, focus: &[usize], lang: Option<&str>) -> String {
    let focus: String = focus.iter().map(|line| format!("{line}, ")).collect();
    let lang = lang.map(|lang| format!("lang: {}, ", string(lang))).unwrap_or_default();
    format!(
        "#let first = {first}\n\
         #let focus = ({focus})\n\
         #show raw.where(block: true): it => grid(\n\
         columns: (auto, 1fr), column-gutter: 0.9em, inset: (y: 0.2em),\n\
         fill: (_, y) => if (first + y) in focus {{ tau-theme.user }} else {{ none }},\n\
         ..it.lines.map(line => (text(fill: tau-theme.dim, str(first + line.number - 1)), line)).flatten(),\n\
         )\n\
         #raw(block: true, {lang}{code})",
        code = string(code.trim_end())
    )
}

pub fn diff(diff: &str, lang: Option<&str>) -> String {
    let (mut marks, mut code) = (String::new(), Vec::new());
    for line in diff.lines() {
        if line.starts_with("diff --git") || line.starts_with("index ") || line.starts_with("--- ") || line.starts_with("+++ ") {
            continue;
        }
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

pub fn listed(items: &[String]) -> String {
    items.iter().map(|item| format!("- {}\n", item.trim().replace('\n', " "))).collect()
}

pub fn string(text: &str) -> String {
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

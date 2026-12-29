//! Typst a plugin writes: text put in it as it is, and a thread's turns as they're shown.

use tau_protocol::{Color, Div, Node, div, text};

/// `text` as a Typst string literal.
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

/// `text` as it goes inside a Typst string literal's quotes.
pub fn escaped(text: &str) -> String {
    let quoted = string(text);
    quoted[1..quoted.len() - 1].to_string()
}

/// Typst that shows `text` as it is, markup and all, on a page with no margin.
pub fn plain(text: &str) -> String {
    format!("#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#{}", string(text.trim_end()))
}

/// A turn of a thread about something (a passage, a card): what was asked, in its bubble; then
/// `answer`, or dots while it's being answered, or "No answer." if none came.
pub fn turn(asked: &str, answer: Vec<Node>, working: bool) -> Div {
    let said = answer.is_empty();
    let turn = div().gap(10).child(div().fill(Color::User).pad(12, 8).round(6).child(Node::Typst { source: plain(asked), whole: true }));
    let turn = turn.children(answer.into_iter().map(|node| div().pad(4, 0).child(node)));
    match (working, said) {
        (true, _) => turn.child(div().pad(4, 0).child(text("…").bold().color(Color::Dim))),
        (false, true) => turn.child(div().pad(4, 0).child(text("No answer.").color(Color::Dim))),
        (false, false) => turn,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn text_is_put_in_typst_as_it_is() {
        assert_eq!(super::string("a \"b\" \\ c\nd"), r#""a \"b\" \\ c\nd""#);
        assert_eq!(super::escaped("say \"hi\""), r#"say \"hi\""#);
        assert!(super::plain("*not bold*\n").ends_with(r#"#"*not bold*""#));
    }
}

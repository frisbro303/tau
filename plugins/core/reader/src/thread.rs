use serde::{Deserialize, Serialize};

use crate::text::Page;

pub const INSTRUCTIONS: &str = "You're helping someone read a PDF in tau's reader. They start a thread at a passage and ask \
about it; the thread floats over the page beside that passage, and stays there as a note.

Answer in Typst markup, briefly: a short paragraph or two, a list if it helps. Math as $sqrt(d_k)$.

Point at the document's text whenever it helps, as a link the reader presses to go there and see it highlighted:

#at(4, \"divide each by\")[footnote 4]

- The first argument is the page number, the second a few words (three to eight) copied exactly from that page's text as you \
were given it, from one line, with no double quotes in them, so they can be found. Never paraphrase them.
- The text in brackets is what's shown: a few words of your sentence, like \"Equation (1)\" or \"the scaling\".
- Link to the definition, assumption, figure or result your answer rests on, wherever it is in the document.
- Plain words, precise, no filler.";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub asked: String,
    pub answer: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub agent: u32,
    pub page: usize,
    pub glyphs: (usize, usize),
    pub turns: Vec<Turn>,
}

impl Thread {
    pub fn question(&self) -> &str {
        self.turns.first().map_or("", |turn| turn.asked.as_str())
    }
}

pub fn whole(pages: &[Page], name: &str) -> String {
    let mut out = format!("The PDF is `{name}`. Its text, page by page, as extracted (math may come out out of order):\n");
    for (ix, page) in pages.iter().enumerate() {
        out.push_str(&format!("\n[page {}]\n{}\n", ix + 1, page.text()));
    }
    out
}

pub fn asked(page: usize, selected: &str, question: &str) -> String {
    format!("The thread is at page {page}, on: \"{selected}\"\n\nThey ask: {question}")
}

pub fn linked(source: &str) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("#at(") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 4..];
        match link(after) {
            Some((page, quote, used)) => {
                let quote = quote.replace('\\', "\\\\").replace('"', "\\\"");
                out.push_str(&format!("#link(\"tau-press:at:{page}:{quote}\")"));
                rest = &after[used..];
                if !rest.starts_with('[') {
                    out.push_str(&format!("[p. {page}]"));
                }
            }
            None if !after.contains(')') => return out,
            None => {
                out.push_str("\\#at(");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn link(after: &str) -> Option<(usize, String, usize)> {
    let digits = after.trim_start();
    let count = digits.chars().take_while(char::is_ascii_digit).count();
    let page: usize = digits[..count].parse().ok()?;
    let rest = digits[count..].trim_start().strip_prefix(',')?.trim_start();
    let mut chars = rest.strip_prefix('"')?.char_indices();
    let mut quote = String::new();
    let end = loop {
        match chars.next()? {
            (_, '\\') => quote.push(chars.next()?.1),
            (ix, '"') => break ix,
            (_, c) => quote.push(c),
        }
    };
    let tail = &rest[1 + end + 1..];
    let close = tail.trim_start().strip_prefix(')')?;
    let used = after.len() - close.len();
    Some((page, quote, used))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_text_press_the_reader() {
        let source = "As #at(4, \"divide each by\")[footnote 4] says, and #at(2, \"the \\\"best\\\" one\") too.";
        assert_eq!(
            linked(source),
            "As #link(\"tau-press:at:4:divide each by\")[footnote 4] says, and #link(\"tau-press:at:2:the \\\"best\\\" one\")[p. 2] too."
        );
    }

    #[test]
    fn a_link_still_coming_is_left_out() {
        assert_eq!(linked("See #at(4, \"divide ea"), "See ");
        assert_eq!(linked("A #at(x) and #at(1, \"y\")[z]"), "A \\#at(x) and #link(\"tau-press:at:1:y\")[z]");
    }
}

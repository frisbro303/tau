use serde::{Deserialize, Serialize};

use crate::text::Page;

pub const INSTRUCTIONS: &str = "You're helping someone read a PDF in tau's reader. They select a passage and ask about it, and you \
answer with a story: a few stops, each at a place in the document, which they go through in order with Tab. At each stop the \
reader moves there, the words you quote light up, and your note shows beside them.

Write every stop like this, and nothing outside the stops:

<stop page=\"4\" quote=\"divide each by\" title=\"Footnote 4\">
The note, in Typst markup: a paragraph or two at most. Math as $sqrt(d_k)$.
</stop>

- `quote`: a few words (three to eight) copied exactly from that page's text as you were given it, from one line, with no \
double quotes in it, so that it can be found and highlighted. Never paraphrase it.
- `title`: a short name for the place, like \"Equation (1)\", \"Footnote 4\" or \"Table 3, row (B)\". Leave it out if there's none.
- Start where the reader is. Go elsewhere when that's where the answer is (a definition, an assumption, a figure, a later \
result) and say why it matters for their question.
- One to five stops. Each note says one thing. Plain words, precise, no filler.
- When they say something in the middle of a story, the stops still to come are dropped: go on from the stop they're at.";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub page: usize,
    pub quote: String,
    pub title: Option<String>,
    pub note: String,
    #[serde(default)]
    pub glyphs: Option<(usize, usize)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Story {
    pub page: usize,
    pub glyphs: (usize, usize),
    pub question: String,
    pub stops: Vec<Stop>,
    pub at: usize,
    #[serde(default)]
    pub said: Vec<String>,
    #[serde(skip)]
    pub heard: String,
    #[serde(skip)]
    pub from: usize,
}

pub fn stops(text: &str) -> Vec<Stop> {
    let mut out = vec![];
    let mut rest = text;
    while let Some(open) = rest.find("<stop") {
        let after = &rest[open + 5..];
        let Some(close) = after.find('>') else { break };
        let Some(end) = after[close..].find("</stop>") else { break };
        let head = &after[..close];
        let note = after[close + 1..close + end].trim().to_string();
        let page = attribute(head, "page").and_then(|p| p.trim().parse().ok()).unwrap_or(0);
        let quote = attribute(head, "quote").unwrap_or_default();
        let title = attribute(head, "title").filter(|t| !t.trim().is_empty());
        out.push(Stop { page, quote, title, note, glyphs: None });
        rest = &after[close + end + 7..];
    }
    out
}

fn attribute(head: &str, name: &str) -> Option<String> {
    let at = head.find(&format!("{name}=\""))? + name.len() + 2;
    let value = &head[at..];
    let mut end = value.len();
    for (ix, _) in value.match_indices('"') {
        let next = value[ix + 1..].trim_start();
        let word = next.chars().take_while(char::is_ascii_alphabetic).count();
        if next.is_empty() || next.starts_with('>') || word > 0 && next[word..].starts_with("=\"") {
            end = ix;
            break;
        }
    }
    Some(value[..end].to_string())
}

pub fn whole(pages: &[Page], name: &str) -> String {
    let mut out = format!("The PDF is `{name}`. Its text, page by page, as extracted (math may come out out of order):\n");
    for (ix, page) in pages.iter().enumerate() {
        out.push_str(&format!("\n[page {}]\n{}\n", ix + 1, page.text()));
    }
    out
}

pub fn asked(page: usize, selected: &str, question: &str) -> String {
    format!("On page {page} the reader selected: \"{selected}\"\n\nThey ask: {question}")
}

pub fn said(story: &Story, text: &str) -> String {
    match story.stops.get(story.at) {
        Some(stop) => format!(
            "The reader is at stop {} of your story (page {}, \"{}\"). They say: {text}\n\nGo on from there with new stops.",
            story.at + 1,
            stop.page,
            stop.quote
        ),
        None => format!("They say: {text}\n\nGo on with new stops."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stops_are_read_as_they_come() {
        let text = "<stop page=\"4\" quote=\"divide each by\" title=\"Footnote 4\">\nWhy $sqrt(d_k)$.\n</stop>\n<stop page=\"9\" quote=\"Table 3\">Half";
        let read = stops(text);
        assert_eq!(read.len(), 1);
        assert_eq!((read[0].page, read[0].quote.as_str(), read[0].title.as_deref()), (4, "divide each by", Some("Footnote 4")));
        assert_eq!(read[0].note, "Why $sqrt(d_k)$.");
        let done = stops(&format!("{text} of it.</stop>"));
        assert_eq!((done.len(), done[1].title.clone()), (2, None));
    }

    #[test]
    fn a_quote_may_have_quotes_in_it() {
        assert_eq!(attribute(" page=\"1\" quote=\"the \"best\" one\" title=\"x\"", "quote").as_deref(), Some("the \"best\" one"));
    }
}

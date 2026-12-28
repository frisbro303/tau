//! Asking about the card being reviewed, as about a passage in the reader: a thread under it,
//! its answers in Typst.

use tau_protocol::{AgentId, Color, Length, Node, Overflow, div, size, text};

use crate::deck::Card;

pub const ASK: &str = "ask";

const HEIGHT: f32 = 18.;

pub const INSTRUCTIONS: &str = "You're helping someone review a flashcard in tau's Cards, their spaced-repetition deck: \
they ask about the card in front of them, to understand it, not only to remember it.

Answer in Typst markup, briefly: a short paragraph or two, a list if it helps. Math as $sqrt(d_k)$. Plain words, \
precise, no filler; no headings, no links.

If they haven't seen the card's answer yet, never hint at it, and don't give it away unless they ask for it \
outright. Answer only what they don't know and need in order to answer the card themselves: what a term or a \
notation in the question means, say. Nothing that narrows down or points towards the answer.";

pub struct Asking {
    pub card: String,
    pub agent: AgentId,
    pub turns: Vec<(String, String)>,
    pub working: bool,
    pub shown: bool,
    /// Whether the agent's been told the card yet, and whether it knows the answer's been seen.
    told: Option<bool>,
}

impl Asking {
    pub fn new(card: String, agent: AgentId) -> Self {
        Self { card, agent, turns: vec![], working: false, shown: true, told: None }
    }

    /// What's sent to ask `question`: the card first, if it's not been told; whether they've
    /// seen its answer, when that's news.
    pub fn prompt(&mut self, card: &Card, revealed: bool, question: &str) -> String {
        let said = match self.told {
            None => {
                let source = card.source.as_ref().map_or(String::new(), |source| {
                    let quote = if source.quote.is_empty() { String::new() } else { format!(", on \"{}\"", source.quote) };
                    format!("\nIt was made from `{}`, page {}{quote}.", source.path, source.page)
                });
                let seen = if revealed { "They've seen its answer." } else { "They haven't seen its answer yet." };
                format!("The card:\n\nFront: {}\n\nBack: {}\n{source}\n\n{seen}\n\nThey ask: {question}", card.front, card.back)
            }
            Some(false) if revealed => format!("(They've seen the answer now.)\n\n{question}"),
            _ => question.to_string(),
        };
        self.told = Some(revealed || self.told == Some(true));
        said
    }
}

pub fn plain(text: &str) -> String {
    format!(
        "#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#\"{}\"",
        text.trim_end().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "")
    )
}

pub fn widget(asking: &Asking, failed: Option<&str>) -> Node {
    let last = asking.turns.len().saturating_sub(1);
    let turns: Vec<Node> = asking
        .turns
        .iter()
        .enumerate()
        .map(|(i, (asked, answer))| {
            let mut said = div().gap(10).child(div().fill(Color::User).pad(12, 8).round(6).child(Node::Typst { source: plain(asked), whole: true }));
            if !answer.trim().is_empty() {
                said = said.child(div().pad(4, 0).child(Node::Typst { source: answer.clone(), whole: false }));
            }
            if asking.working && i == last {
                said = said.child(div().pad(4, 0).child(text("…").bold().color(Color::Dim)));
            } else if answer.trim().is_empty() {
                said = said.child(div().pad(4, 0).child(text("No answer.").color(Color::Dim)));
            }
            said.into()
        })
        .collect();
    let asked = !turns.is_empty();
    let placeholder = if asked { "Ask more…" } else { "Ask about this card…" };
    let list = div().id(format!("asked:{}", asking.agent)).gap(10).children(turns).style(|s| {
        (s.grow, s.shrink, s.min_height, s.overflow_y) = (Some(1.), Some(1.), Some(Length::Rem(0.)), Some(Overflow::Latest));
    });
    div()
        .id(format!("asking:{}", asking.agent))
        .gap(4)
        .pad(12, 6)
        .round(6)
        .fill(Color::Surface)
        .border(Color::Border)
        .children(asked.then_some(list))
        .child(div().child(Node::Field { id: ASK.into(), placeholder: placeholder.into() }))
        .children(failed.map(|failed| text(failed.to_string()).size(size::SMALL).color(Color::Danger)))
        .style(|s| {
            s.width = Some(Length::Percent(100.));
            s.max_height = Some(Length::Rem(HEIGHT));
            if asked {
                s.height = Some(Length::Rem(HEIGHT));
            }
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deck::Source;

    #[test]
    fn the_card_is_told_once_and_seeing_its_answer_when_that_is_news() {
        let source = Source { path: "/p/a.pdf".into(), page: 3, quote: "a simplex".into(), peek: None, glyphs: None };
        let card = Card { id: "c".into(), front: "What is $K$?".into(), back: "A complex.".into(), source: Some(source), state: crate::fsrs::State::new(0) };
        let mut asking = Asking::new("c".into(), 1);
        let first = asking.prompt(&card, false, "Why?");
        assert!(first.contains("Front: What is $K$?") && first.contains("Back: A complex.") && first.contains("page 3, on \"a simplex\""));
        assert!(first.contains("haven't seen its answer") && first.ends_with("They ask: Why?"));
        assert_eq!(asking.prompt(&card, false, "And?"), "And?");
        assert_eq!(asking.prompt(&card, true, "So?"), "(They've seen the answer now.)\n\nSo?");
        assert_eq!(asking.prompt(&card, true, "Ok"), "Ok");
    }
}

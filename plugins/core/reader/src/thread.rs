use serde::{Deserialize, Serialize};

use crate::text::Page;

macro_rules! card_rules {
    () => {
        "- Cards are for what's worth knowing by heart: definitions, statements (theorems, lemmas, propositions, formulas), \
named results and what a notation means. Not the paper's narrative, its examples or its asides: if the passage holds \
none of that, card the definition or statement it rests on.
- One card, one thing to recall. The front asks a single question, and its answer is a single item: a term, a \
formula, one condition, one fact, one short statement. Never two questions joined by \"and\", never \"what is it \
and why\", and never a question whose answer is a list: not \"What are the conditions for…?\", \"What are the \
properties of…?\", \"What are the steps of…?\", \"What are the assumptions of…?\". A list is a card per item, \
each front giving what's needed to single that item out: \"Besides being symmetric, what must $k$ be to be a \
valid kernel?\", \"Which condition on the cover does the nerve theorem need?\", \"In Adam, what is divided by \
$sqrt(hat(v)_t) + epsilon$?\"
- Answerable without the PDF at hand: \"What is a simplicial complex?\", \"What does $Omega_i$ denote?\"
- A definition's back gives the definition. A statement with several hypotheses isn't asked for whole: give the \
hypotheses on the front and ask what follows (\"If $U$ is a good open cover of $X$, what is its nerve to $X$?\"), \
or ask for the one hypothesis that matters most. A short statement can be asked for whole.
- What's best known as a picture (a shape, a construction, a configuration, how something looks or moves) can be a \
card whose front asks to picture it (\"Sketch a 2-simplex and its faces.\", \"Visualize the dual cell of a vertex.\") \
and whose back is a figure drawn in Typst with CeTZ, a line or two of words under it if they help:
  `#import \"@preview/cetz:0.4.2\": canvas, draw` then `#canvas({ import draw: * ... })` (`line`, `circle`, `rect`, \
`bezier`, `content` for labels, `fill`/`stroke` as you like). It's shown on a dark card: draw in `tau-theme.foreground`, \
`tau-theme.accent`, `tau-theme.link` and `tau-theme.muted` (`stroke: tau-theme.foreground`, fills as \
`tau-theme.accent.transparentize(70%)`), never black. Keep it small and simple: a few shapes, labelled. Only when a picture \
is what there is to remember; most cards are words.
- If there's more than one thing to ask, that's more than one card.
- Before you reply, read each card's back: if it holds more than one thing to recall (a list, several conditions, \
\"A; also B\"), split it into more cards, or narrow its front till it doesn't.
- The back is no longer than that needs: a phrase, a formula, the statement itself.
- Both in Typst markup, math as $sqrt(d_k)$. No headings, no links, nothing else around the card."
    };
}

pub const INSTRUCTIONS: &str = concat!(
    "You're helping someone read a PDF in tau's reader. They start a thread at a passage and ask \
about it; the thread floats over the page beside that passage, and stays there as a note.

Answer in Typst markup, briefly: a short paragraph or two, a list if it helps. Math as $sqrt(d_k)$.

Point at the document's text whenever it helps, as a link the reader presses to go there and see it highlighted:

#at(4, \"divide each by\")[footnote 4]

- The first argument is the page number, the second a few words (three to eight) copied exactly from that page's text as you \
were given it, from one line, with no double quotes in them, so they can be found. Never paraphrase them.
- The text in brackets is what's shown: a few words of your sentence, like \"Equation (1)\" or \"the scaling\".
- Link to the definition, assumption, figure or result your answer rests on, wherever it is in the document.
- Plain words, precise, no filler.

When they ask for a flashcard (or more), write it in your answer as a block fenced with ```card and ```: its \
front, then a line with only `---`, then its back; more than one, a line with only `===` between them. It's taken \
out of your answer and shown to them to add to their deck. Make it of what they ask for, or else of what the \
thread's been about, the way flashcards are written:

",
    card_rules!(),
    "

A line or two besides the block is enough; don't repeat the card in words."
);

pub const CARD: &str = concat!(
    "You write flashcards from a PDF someone is reading in tau's reader: they select a passage, and you write \
one card that keeps what matters in it, for spaced repetition.

Reply with the card only: its front, then a line with only `---`, then its back.

",
    card_rules!(),
    "

One card is usual. Only if the passage holds a few separate things worth remembering, write up to three, one after \
another, with a line with only `===` between them; up to five when a list was split."
);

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
    /// Its agent's gone (it was deleted, then undone, or tau was relaunched): what was said is
    /// told it again.
    #[serde(skip_serializing, default = "gone")]
    pub forgotten: bool,
}

fn gone() -> bool {
    true
}

pub fn whole(pages: &[Page], name: &str) -> String {
    let mut out = format!("The PDF is `{name}`. Its text, page by page, as extracted (math may come out out of order):\n");
    for (ix, page) in pages.iter().enumerate() {
        out.push_str(&format!("\n[page {}]\n{}\n", ix + 1, page.text()));
    }
    out
}

pub fn asked(page: usize, selected: &str, said: &str, question: &str) -> String {
    format!("The thread is at page {page}, on: \"{selected}\"\n\n{said}They ask: {question}")
}

pub fn said(turns: &[Turn]) -> String {
    if turns.is_empty() {
        return String::new();
    }
    let said: String = turns.iter().map(|turn| format!("They asked: {}\nYou answered: {}\n\n", turn.asked, turn.answer)).collect();
    format!("What was said in the thread so far:\n\n{said}")
}

pub fn carded(page: usize, selected: &str) -> String {
    format!("Write a card from this passage, on page {page}: \"{selected}\"")
}

pub fn cards(reply: &str) -> Vec<(String, String)> {
    let mut all = vec![];
    let mut one = vec![];
    for line in reply.lines().chain(["==="]) {
        if line.trim() == "===" {
            all.extend(card(&one.join("\n")));
            one.clear();
        } else {
            one.push(line);
        }
    }
    all
}

/// `answer` without the flashcards written in it (one still being written too), and those cards.
pub fn carded_in(answer: &str) -> (String, Vec<(String, String)>) {
    let mut shown = String::new();
    let mut cards = vec![];
    let mut rest = answer;
    while let Some(at) = rest.find("```card") {
        shown.push_str(&rest[..at]);
        let inside = &rest[at + "```card".len()..];
        let (body, after) = match inside.find("```") {
            Some(end) => (&inside[..end], &inside[end + 3..]),
            None => (inside, ""),
        };
        if !after.is_empty() || inside.contains("```") {
            cards.extend(self::cards(body));
        }
        rest = after;
    }
    shown.push_str(rest);
    (shown.trim().to_string(), cards)
}

pub fn card(reply: &str) -> Option<(String, String)> {
    let reply = reply.trim().trim_start_matches("```typst").trim_start_matches("```typ").trim_matches('`').trim();
    let lines: Vec<&str> = reply.lines().collect();
    let split = lines.iter().position(|line| line.trim() == "---")?;
    let (front, back) = (lines[..split].join("\n").trim().to_string(), lines[split + 1..].join("\n").trim().to_string());
    (!front.is_empty() && !back.is_empty()).then_some((front, back))
}

const PEEK_WIDTH: f32 = 560.;

pub fn linked(source: &str, peek: impl Fn(usize, &str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some(at) = rest.find("#at(") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 4..];
        match link(after) {
            Some((page, quote, used)) => {
                let shown = peek(page, &quote).map_or(String::new(), |peek| format!("\\u{{1f}}{}", escaped(&peek)));
                out.push_str(&format!("#link(\"tau-press:at:{page}:{}{shown}\")", escaped(&quote.replace('\u{1f}', ""))));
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

pub fn plain(text: &str) -> String {
    format!(
        "#set page(margin: 0pt)\n#set text(top-edge: \"ascender\", bottom-edge: \"descender\")\n#\"{}\"",
        text.trim_end().replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "")
    )
}

fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n")
}

pub fn peek(path: &str, page: usize, width: f32, height: f32, marks: &[(f32, f32, f32, f32)]) -> String {
    let k = PEEK_WIDTH / width.max(1.);
    let top = marks.iter().map(|m| m.1).fold(f32::MAX, f32::min);
    let bottom = marks.iter().map(|m| m.1 + m.3).fold(0f32, f32::max);
    let band = (bottom - top + 90.).clamp(90., height);
    let from = (top - (band - (bottom - top)) / 2.).clamp(0., (height - band).max(0.));
    let lit: String = marks
        .iter()
        .map(|(x, y, w, h)| {
            format!(
                "#place(top + left, dx: {:.1}pt, dy: {:.1}pt, rect(width: {:.1}pt, height: {:.1}pt, radius: 1pt, fill: rgb(194, 65, 12, 70)))\n",
                (x - 1.5) * k,
                (y - 1.) * k,
                (w + 3.) * k,
                (h + 2.) * k
            )
        })
        .collect();
    format!(
        "#set page(width: {PEEK_WIDTH}pt, height: {:.1}pt, margin: 0pt, fill: white)\n#place(top + left, dy: {:.1}pt, box(width: 100%, height: {:.1}pt)[\n#place(top + left, image(\"{}\", page: {page}, width: 100%))\n{lit}])",
        band * k,
        -from * k,
        height * k,
        escaped(path)
    )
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
            linked(source, |_, _| None),
            "As #link(\"tau-press:at:4:divide each by\")[footnote 4] says, and #link(\"tau-press:at:2:the \\\"best\\\" one\")[p. 2] too."
        );
    }

    #[test]
    fn a_link_still_coming_is_left_out() {
        assert_eq!(linked("See #at(4, \"divide ea", |_, _| None), "See ");
        assert_eq!(linked("A #at(x) and #at(1, \"y\")[z]", |_, _| None), "A \\#at(x) and #link(\"tau-press:at:1:y\")[z]");
    }

    #[test]
    fn a_card_is_its_front_and_back_either_side_of_a_rule() {
        assert_eq!(card("What is $x$?\n---\nA variable.\n"), Some(("What is $x$?".into(), "A variable.".into())));
        assert_eq!(card("```typst\nQ\n---\nA\n```"), Some(("Q".into(), "A".into())));
        assert_eq!(card("No rule here"), None);
        assert_eq!(card("Q\n---\n"), None);
    }

    #[test]
    fn a_reply_may_hold_a_few_cards() {
        assert_eq!(cards("A\n---\nB\n===\nC\n---\nD"), vec![("A".into(), "B".into()), ("C".into(), "D".into())]);
        assert_eq!(cards("```typst\nA\n---\nB\n```"), vec![("A".into(), "B".into())]);
        assert!(cards("nothing").is_empty());
    }

    #[test]
    fn a_link_may_say_what_to_show_as_the_mouse_rests_on_it() {
        let shown = linked("#at(1, \"y\")[z]", |page, quote| Some(format!("#image(\"{quote}\", page: {page})")));
        assert_eq!(shown, "#link(\"tau-press:at:1:y\\u{1f}#image(\\\"y\\\", page: 1)\")[z]");
    }

    #[test]
    fn a_threads_cards_are_taken_out_of_its_answer() {
        let answer = "Here it is.\n```card\nWhat is $K$?\n---\nA complex.\n===\nWhat is $V$?\n---\nIts vertices.\n```\nAsk for more.";
        let (shown, cards) = carded_in(answer);
        assert_eq!(shown, "Here it is.\n\nAsk for more.");
        assert_eq!(cards, [("What is $K$?".into(), "A complex.".into()), ("What is $V$?".into(), "Its vertices.".into())]);
        let (shown, cards) = carded_in("Writing:\n```card\nWhat is");
        assert_eq!((shown.as_str(), cards.len()), ("Writing:", 0), "one still being written is hidden, not taken");
        assert_eq!(carded_in("No card."), ("No card.".into(), vec![]));
        assert!(INSTRUCTIONS.contains("```card") && INSTRUCTIONS.contains("One card, one thing to recall") && CARD.contains("One card, one thing"));
    }
}

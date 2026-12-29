//! The flashcard deck is a log of what was done to it, a line each: cards added (again, to
//! change one), reviewed, reset, deferred and deleted.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub const FILE: &str = "~/.tau/cards.jsonl";

/// Where a card's from: a passage of a PDF.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub path: String,
    pub page: usize,
    #[serde(default)]
    pub quote: String,
    /// Typst that shows the passage, lit, on its page.
    #[serde(default)]
    pub peek: Option<String>,
    #[serde(default)]
    pub glyphs: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Add {
        id: String,
        front: String,
        back: String,
        #[serde(default)]
        source: Option<Source>,
        #[serde(default)]
        t: i64,
    },
    Review {
        id: String,
        rating: u8,
        t: i64,
    },
    Reset {
        id: String,
        t: i64,
    },
    Defer {
        id: String,
        days: i64,
        t: i64,
    },
    Delete {
        id: String,
    },
}

/// The log's lines, those it can read.
pub fn parse(text: &str) -> Vec<Op> {
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// The cards the log has, as last added and not deleted since: id, front, back and source.
pub fn cards(ops: &[Op]) -> Vec<(&str, &str, &str, Option<&Source>)> {
    let mut cards: Vec<(&str, &str, &str, Option<&Source>)> = vec![];
    for op in ops {
        match op {
            Op::Add { id, front, back, source, .. } => {
                cards.retain(|(had, ..)| had != id);
                cards.push((id, front, back, source.as_ref()));
            }
            Op::Delete { id } => cards.retain(|(had, ..)| had != id),
            _ => {}
        }
    }
    cards
}

/// Whether two fronts ask the same: the same words, or nearly all of them shared.
pub fn alike(a: &str, b: &str) -> bool {
    let words = |text: &str| -> BTreeSet<String> {
        text.split(|c: char| !c.is_alphanumeric()).filter(|word| word.chars().count() > 2).map(str::to_lowercase).collect()
    };
    let (a, b) = (words(a), words(b));
    if a.is_empty() || b.is_empty() {
        return a == b;
    }
    a.intersection(&b).count() as f64 / a.union(&b).count() as f64 >= 0.8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deck_is_what_was_added_and_not_deleted() {
        let log = r#"{"add":{"id":"a","front":"What is K?","back":"A complex.","source":{"path":"/p.pdf","page":3,"quote":"","glyphs":[10,20]}}}
{"add":{"id":"b","front":"Gone?","back":"Yes."}}
{"review":{"id":"a","rating":3,"t":1}}
{"delete":{"id":"b"}}
not a line"#;
        let ops = parse(log);
        assert_eq!(ops.len(), 4);
        let cards = cards(&ops);
        assert_eq!(cards.len(), 1);
        let source = cards[0].3.unwrap();
        assert_eq!((cards[0].0, source.path.as_str(), source.page, source.glyphs), ("a", "/p.pdf", 3, Some((10, 20))));
    }

    #[test]
    fn fronts_alike_ask_the_same() {
        assert!(alike("What is a simplicial complex?", "what is a *simplicial complex*"));
        assert!(!alike("What is a simplicial complex?", "What is a simplicial map?"));
    }
}

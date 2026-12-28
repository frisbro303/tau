use std::collections::BTreeSet;

use serde_json::Value;

pub const FILE: &str = "~/.tau/cards.jsonl";

#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub front: String,
    pub back: String,
    pub path: String,
    pub page: usize,
    pub glyphs: Option<(usize, usize)>,
}

/// The cards in the deck, as its log has them: added, and not deleted since.
pub fn cards(text: &str) -> Vec<Made> {
    let mut cards: Vec<(String, Made)> = vec![];
    for op in text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        if let Some(add) = op.get("add") {
            let id = add["id"].as_str().unwrap_or_default().to_string();
            let source = &add["source"];
            let glyphs = source["glyphs"].as_array().and_then(|g| Some((g.first()?.as_u64()? as usize, g.get(1)?.as_u64()? as usize)));
            let made = Made {
                front: add["front"].as_str().unwrap_or_default().into(),
                back: add["back"].as_str().unwrap_or_default().into(),
                path: source["path"].as_str().unwrap_or_default().into(),
                page: source["page"].as_u64().unwrap_or(0) as usize,
                glyphs,
            };
            cards.retain(|(had, _)| *had != id);
            cards.push((id, made));
        } else if let Some(id) = op.get("delete").and_then(|delete| delete["id"].as_str()) {
            cards.retain(|(had, _)| had != id);
        }
    }
    cards.into_iter().map(|(_, made)| made).collect()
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
{"delete":{"id":"b"}}"#;
        let cards = cards(log);
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].path.as_str(), cards[0].page, cards[0].glyphs), ("/p.pdf", 3, Some((10, 20))));
    }

    #[test]
    fn fronts_alike_ask_the_same() {
        assert!(alike("What is a simplicial complex?", "what is a *simplicial complex*"));
        assert!(!alike("What is a simplicial complex?", "What is a simplicial map?"));
    }
}

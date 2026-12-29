//! What the reader knows of the deck: the cards in it, and where they're from.

pub use deck_log::{FILE, alike};

#[derive(Clone, Debug, PartialEq)]
pub struct Made {
    pub front: String,
    pub back: String,
    pub path: String,
    pub page: usize,
    pub glyphs: Option<(usize, usize)>,
}

/// The cards in the deck, its log `text` as it is.
pub fn cards(text: &str) -> Vec<Made> {
    let ops = deck_log::parse(text);
    deck_log::cards(&ops)
        .into_iter()
        .map(|(_, front, back, source)| Made {
            front: front.into(),
            back: back.into(),
            path: source.map(|source| source.path.clone()).unwrap_or_default(),
            page: source.map_or(0, |source| source.page),
            glyphs: source.and_then(|source| source.glyphs),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_deck_is_what_was_added_and_not_deleted() {
        let log = r#"{"add":{"id":"a","front":"What is K?","back":"A complex.","source":{"path":"/p.pdf","page":3,"quote":"","glyphs":[10,20]}}}
{"add":{"id":"b","front":"Gone?","back":"Yes."}}
{"delete":{"id":"b"}}"#;
        let cards = super::cards(log);
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].path.as_str(), cards[0].page, cards[0].glyphs), ("/p.pdf", 3, Some((10, 20))));
    }
}

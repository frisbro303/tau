//! `cards`' command: flashcards proposed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Told, Tool};

/// Propose a flashcard for the user's deck, reviewed in tau's Cards (spaced repetition): it's
/// shown to them, and added if they accept it. Write it as the `flashcards` skill says (read it
/// first). Give its `source` if it comes from a PDF.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Add {
    /// The question, in Typst.
    pub front: String,
    /// The answer, in Typst.
    pub back: String,
    /// Where it's from: the PDF's full path, the page (from 1), and a few words copied exactly
    /// from that page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

impl Call for Add {
    const COMMAND: &'static str = "cards.add";
    type Said = Told;
    const ASKS: bool = true;
}

impl Tool for Add {}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Source {
    pub path: String,
    pub page: usize,
    #[serde(default)]
    pub quote: String,
    /// Given by tau's reader: the passage's glyphs on its page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub glyphs: Option<(usize, usize)>,
    /// Given by tau's reader: Typst that shows the passage, lit, on its page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub peek: Option<String>,
}

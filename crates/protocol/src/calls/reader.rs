//! `reader`'s command, a PDF opened; and what a session of it is opened with.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Props, Told, Tool};

/// Open a PDF in tau's reader, a session of its own beside this one that the user goes to with
/// ⌥Tab. There they start threads at passages and ask about them; the answers link to the
/// text, and the threads stay as notes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Open {
    /// The PDF's full path.
    pub path: String,
}

impl Call for Open {
    const COMMAND: &'static str = "reader.open";
    type Said = Told;
}

impl Tool for Open {}

/// A PDF opened in the reader, and where, if it's said: a passage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Passage>,
}

impl Props for Opened {
    const PLUGIN: &'static str = "reader";
}

/// A passage: on its page (from 1), by its glyphs if they're known, or else by its words.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Passage {
    pub page: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glyphs: Option<(usize, usize)>,
}

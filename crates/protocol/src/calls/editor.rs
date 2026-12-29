//! `editor`'s command, a file opened; and what a session of it is opened with.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Props, Told, Tool};

/// Open a file in tau's editor, a session of its own beside this one that the user goes to
/// with ⌥Tab: a Typst document or code, say. Files opened join the editor's others, a tab
/// each. Give `line` (from 1) to put the cursor there: where you left the user something to
/// write, say. What they type is saved to the file as they go, so read it again before you
/// change it. Your own edits to it show up in the editor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Open {
    /// The file's full path. It's made if it isn't there.
    pub path: String,
    /// The line to put the cursor on, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// The column on that line, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u64>,
}

impl Call for Open {
    const COMMAND: &'static str = "editor.open";
    type Said = Told;
}

impl Tool for Open {}

/// A file opened in the editor, and where, if it's said: a line and a character in it (from 0).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<At>,
}

impl Props for Opened {
    const PLUGIN: &'static str = "editor";
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct At {
    pub line: usize,
    #[serde(default)]
    pub character: usize,
}

//! `editor`'s command: a file opened.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Told, Tool};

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

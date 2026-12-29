//! `reader`'s command: a PDF opened.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Told, Tool};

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

//! `ghost`'s command: what's likely typed next.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Call;

/// The rest of the line at byte offset `at` in `text` (of the file `path`), as a model would go
/// on: none, if nothing's clearly next.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Complete {
    pub path: String,
    pub text: String,
    pub at: usize,
}

impl Call for Complete {
    const COMMAND: &'static str = "ghost.complete";
    type Said = String;
}

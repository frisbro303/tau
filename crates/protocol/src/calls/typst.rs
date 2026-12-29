//! `typst`'s commands: what Typst makes of a source.

use super::Call;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// What's wrong in a Typst source: each problem's byte range, what it is, and whether it's an
/// error.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Check {
    pub source: String,
    /// The folder the source is in: what it imports and reads is from there
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

impl Call for Check {
    const COMMAND: &'static str = "typst.check";
    type Said = Vec<crate::Problem>;
}

/// What Typst offers to finish what's typed at the byte offset `at` in a source: each replaces
/// `from` up to `at`. None, if it offers nothing there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Complete {
    pub source: String,
    pub at: usize,
    /// The folder the source is in: what it imports and reads is from there
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

impl Call for Complete {
    const COMMAND: &'static str = "typst.complete";
    type Said = Option<Offered>;
}

/// What Typst offers to finish what's typed: each choice replaces `from` up to where it's typed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Offered {
    pub from: usize,
    pub choices: Vec<crate::Completion>,
}

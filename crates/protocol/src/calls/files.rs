//! `files`' commands: the user's files, read, written and changed.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Call;

/// Read a text file, or look at an image (PNG, JPEG, GIF, WebP). Text is cut at 2000 lines or
/// 50KB; use offset/limit for more. With whole: the text whole, uncut; with bytes: the file's
/// bytes, in base64.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Read {
    /// Path to the file (from home, or absolute)
    pub path: String,
    /// Line to start at (1-indexed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    /// Most lines to read
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub whole: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bytes: bool,
}

impl Call for Read {
    const COMMAND: &'static str = "files.read";
    /// Text; or, of an image, `{text, image: {mime, data}}`; or with `bytes`, base64.
    type Said = Value;
}

/// Write a file, creating it and its folders if need be, or replacing it (or, with append,
/// adding to its end).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Write {
    /// Path to the file (from home, or absolute)
    pub path: String,
    pub content: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub append: bool,
    /// Only say what it would change, as a diff: nothing's written
    #[serde(default, skip_serializing_if = "is_false")]
    pub dry: bool,
}

impl Call for Write {
    const COMMAND: &'static str = "files.write";
    type Said = Written;
}

/// Edit a file by exact replacement. Each oldText must match exactly once in the original
/// file; edits must not overlap.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Edit {
    /// Path to the file (from home, or absolute)
    pub path: String,
    pub edits: Vec<Replace>,
    /// Only say what it would change, as a diff: nothing's written
    #[serde(default, skip_serializing_if = "is_false")]
    pub dry: bool,
}

impl Call for Edit {
    const COMMAND: &'static str = "files.edit";
    type Said = Written;
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Replace {
    #[serde(rename = "oldText")]
    pub old_text: String,
    #[serde(rename = "newText")]
    pub new_text: String,
}

/// What a write or an edit did, and the diff of it: none, if nothing changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Written {
    pub text: String,
    #[serde(default)]
    pub diff: Option<String>,
}

/// What's in a folder: each file's name, whether it's a folder, and when it last changed
/// (milliseconds since 1970).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct List {
    /// Path to the file (from home, or absolute)
    pub path: String,
}

impl Call for List {
    const COMMAND: &'static str = "files.list";
    type Said = Vec<crate::File>;
}

fn is_false(value: &bool) -> bool {
    !value
}

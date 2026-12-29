//! `lsp`'s commands: language servers, for editors and readers.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Call;

/// The link round a line of a file's code: `tau-code:<line>:<path>`.
pub const CODE: &str = "tau-code:";
/// The link round code with no file: `tau-word:<lang>`, the language as its fence says.
pub const WORD: &str = "tau-word:";

/// A file as it is in the caller's editor, to its language server, as of its `version`:
/// its whole `text`, or the `changes` made to it since `base`, the version last sent. If
/// what it has of the file isn't as of `base`, it fails as `OutOfStep`: the whole text's to
/// be sent again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Edit {
    pub path: String,
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub base: u64,
    #[serde(default)]
    pub changes: Vec<Change>,
}

/// `from..to` of the text (bytes), as it was after the changes before, made `text`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub text: String,
}

impl Call for Edit {
    const COMMAND: &'static str = "lsp.edit";
    type Said = ();
}

/// A file no longer in the caller's editor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Close {
    pub path: String,
}

impl Call for Close {
    const COMMAND: &'static str = "lsp.close";
    type Said = ();
}

/// What's wrong in a file, once it's changed more than `after` times.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Problems {
    pub path: String,
    #[serde(default)]
    pub after: u64,
}

impl Call for Problems {
    const COMMAND: &'static str = "lsp.problems";
    type Said = Found;
}

/// What's wrong in a file, and how many times that's changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Found {
    pub changed: u64,
    pub problems: Vec<Problem>,
}

/// `from..to` of a file's text, in bytes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    pub from: usize,
    pub to: usize,
    pub error: bool,
    pub message: String,
}

/// What could be typed at byte `at` of a file whose text is `text`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Complete {
    pub path: String,
    pub text: String,
    pub at: usize,
}

impl Call for Complete {
    const COMMAND: &'static str = "lsp.complete";
    type Said = Vec<Completion>;
}

/// What could be typed: `insert` put in from `from` (if the server says where it starts)
/// to the cursor; what's typed is matched against `filter`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Completion {
    pub label: String,
    pub insert: String,
    #[serde(default)]
    pub from: Option<usize>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub filter: String,
}

/// Where what's at byte `at` of a file whose text is `text` is made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Definition {
    pub path: String,
    pub text: String,
    pub at: usize,
}

impl Call for Definition {
    const COMMAND: &'static str = "lsp.definition";
    type Said = Option<Place>;
}

/// A place in a file: `line` from 0, `character` in UTF-16 units along it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub character: usize,
}

/// What `word`, near `column` (characters, from 0) on `line` (from 1) of a file, is: Typst.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hover {
    pub path: String,
    pub line: usize,
    #[serde(default)]
    pub column: usize,
    pub word: String,
}

impl Call for Hover {
    const COMMAND: &'static str = "lsp.hover";
    type Said = Option<Hovered>;
}

/// What a word is, as Typst; not `settled` if its server's still reading the project, and
/// may say more if it's asked again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hovered {
    pub typst: String,
    #[serde(default)]
    pub settled: bool,
}

/// What `word` in a link round code is ([`CODE`], or [`WORD`] for code with no file, looked
/// for in the projects of the files `near`: none, if none's given): Typst.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Peek {
    pub url: String,
    pub word: String,
    #[serde(default)]
    pub column: usize,
    #[serde(default)]
    pub near: Vec<String>,
}

impl Call for Peek {
    const COMMAND: &'static str = "lsp.peek";
    type Said = Option<Hovered>;
}

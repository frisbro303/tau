//! What's said with a language server: JSON-RPC, and the part of the Language Server Protocol
//! tau speaks. What tau doesn't read of a server's answers, it doesn't name.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A message as it's sent: a request (with an `id`), or a notification.
#[derive(Serialize)]
pub struct Outgoing<'a, P> {
    pub jsonrpc: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<i64>,
    pub method: &'a str,
    pub params: P,
}

/// An answer to a request of the server's.
#[derive(Serialize)]
pub struct Answer {
    pub jsonrpc: &'static str,
    pub id: Value,
    pub result: Value,
}

/// A message as it comes: a request of the server's (`method` and `id`), a notification
/// (`method`), or an answer (`id`, and `result` or `error`).
#[derive(Deserialize)]
pub struct Incoming {
    #[serde(default)]
    pub id: Option<Value>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Value,
    #[serde(default)]
    pub result: Value,
    #[serde(default)]
    pub error: Option<Failure>,
}

#[derive(Deserialize)]
pub struct Failure {
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: usize,
    pub character: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

#[derive(Serialize)]
pub struct Document<'a> {
    pub uri: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Initialize<'a> {
    pub process_id: u32,
    pub root_uri: &'a str,
    pub workspace_folders: [Folder<'a>; 1],
    pub capabilities: Value,
    pub initialization_options: &'a Value,
    pub client_info: Client,
}

#[derive(Serialize)]
pub struct Folder<'a> {
    pub uri: &'a str,
    pub name: &'a str,
}

#[derive(Serialize)]
pub struct Client {
    pub name: &'static str,
}

#[derive(Serialize)]
pub struct Empty {}

#[derive(Serialize)]
pub struct Cancel {
    pub id: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DidOpen<'a> {
    pub text_document: Opened<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened<'a> {
    pub uri: &'a str,
    pub language_id: &'a str,
    pub version: i64,
    pub text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DidChange<'a> {
    pub text_document: Versioned<'a>,
    pub content_changes: [Whole<'a>; 1],
}

#[derive(Serialize)]
pub struct Versioned<'a> {
    pub uri: &'a str,
    pub version: i64,
}

/// A change that's the whole text.
#[derive(Serialize)]
pub struct Whole<'a> {
    pub text: &'a str,
}

/// A place in a document, asked about.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct At<'a> {
    pub text_document: Document<'a>,
    pub position: Position,
}

/// A place completions are asked for: invoked, not triggered by a character.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompleteAt<'a> {
    pub text_document: Document<'a>,
    pub position: Position,
    pub context: Trigger,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trigger {
    pub trigger_kind: u8,
}

#[derive(Serialize)]
pub struct Query<'a> {
    pub query: &'a str,
}

/// What `workspace/configuration` asks for: one setting each.
#[derive(Deserialize)]
pub struct Configuration {
    #[serde(default)]
    pub items: Vec<Value>,
}

/// `$/progress`: work the server's begun, or ended.
#[derive(Deserialize)]
pub struct Progress {
    pub token: Value,
    pub value: Stage,
}

#[derive(Deserialize)]
pub struct Stage {
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Deserialize)]
pub struct Published {
    pub uri: String,
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Deserialize)]
pub struct Diagnostic {
    pub range: Range,
    /// 1 an error, 2 a warning, 3 information, 4 a hint; none, an error.
    #[serde(default)]
    pub severity: Option<u8>,
    #[serde(default)]
    pub message: String,
}

#[derive(Deserialize)]
pub struct Hover {
    pub contents: Contents,
}

/// A hover's contents: markup, a marked string, or a list of them.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Contents {
    Marked(Marked),
    Markup { value: String },
    Many(Vec<Marked>),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Marked {
    Plain(String),
    Code { language: String, value: String },
}

/// Where something's defined: one place, or a list of places or links.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Definition {
    One(Location),
    Many(Vec<Located>),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Located {
    Link(Link),
    Location(Location),
}

#[derive(Deserialize)]
pub struct Location {
    pub uri: String,
    pub range: Range,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub target_uri: String,
    pub target_selection_range: Range,
}

/// What could be typed: the items, or a list of them.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Completions {
    Items(Vec<Item>),
    List { items: Vec<Item> },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub label: String,
    #[serde(default)]
    pub text_edit: Option<TextEdit>,
    #[serde(default)]
    pub insert_text: Option<String>,
    #[serde(default)]
    pub label_details: Option<LabelDetails>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub filter_text: Option<String>,
    #[serde(default)]
    pub sort_text: Option<String>,
}

/// What a completion puts in, and where: over a range, or (inserting or replacing) over the one it replaces.
#[derive(Deserialize)]
#[serde(untagged)]
pub enum TextEdit {
    Edit {
        range: Range,
        #[serde(rename = "newText")]
        new_text: String,
    },
    InsertReplace {
        replace: Range,
        #[serde(rename = "newText")]
        new_text: String,
    },
}

#[derive(Deserialize)]
pub struct LabelDetails {
    #[serde(default)]
    pub detail: Option<String>,
}

/// A name the server found in the project.
#[derive(Deserialize)]
pub struct Symbol {
    pub name: String,
    pub location: SymbolLocation,
}

/// Where a symbol is: its range, unless the server leaves that to be asked for.
#[derive(Deserialize)]
pub struct SymbolLocation {
    pub uri: String,
    #[serde(default)]
    pub range: Option<Range>,
}

//! The commands tau's own plugins give, typed: what each is given, and what it says. A caller
//! uses one with `tau_sdk::tasks::call`, its plugin reads it with [`Call::read`] and lists it
//! with [`tool`], if agents may use it, or [`command`], if only plugins may; on the wire, each
//! is its JSON.
//!
//! What a command's given is described by its type: the type's doc comment is the command's
//! description, its fields' are theirs, and its JSON Schema is made from it. Models read
//! them as they are, so they're written for models.

pub mod agent;
pub mod cards;
pub mod chat;
pub mod editor;
pub mod files;
pub mod ghost;
pub mod lsp;
pub mod reader;
pub mod shell;
pub mod typst;
pub mod web;

use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{Command, Error, ErrorKind};

/// A command, as what it's given: its name, what it says, and what it does past that.
pub trait Call: Serialize + DeserializeOwned + JsonSchema {
    /// Its name in full: `plugin.command`.
    const COMMAND: &'static str;
    type Said: Serialize + DeserializeOwned;
    /// An agent's call of it waits for the user even where other calls run without asking.
    const ASKS: bool = false;
    /// What it does changes files.
    const CHANGES: bool = false;
    /// Given `"dry": true`, it changes nothing, and says what it would (a diff).
    const DRY: bool = false;
    /// It's given what its caller may use, and every skill there is.
    const GIVEN: bool = false;

    /// What a use of it was given, read.
    fn read(input: Value) -> Result<Self, Error> {
        serde_json::from_value(input).map_err(|why| Error::new(ErrorKind::Invalid, format!("`{}` was given what it can't read: {why}", Self::COMMAND)))
    }
}

/// What a plugin's sessions are opened with (`Cmd::Start`, `Flags::props`, `Msg::Props`),
/// typed. Its `at`, if it has one, is where in it: one opened with the same props but for `at`
/// is the same session, gone there.
pub trait Props: Serialize + DeserializeOwned + Default {
    /// The plugin they're for.
    const PLUGIN: &'static str;

    /// Read: none given, the defaults.
    fn read(props: &Value) -> Result<Self, Error> {
        if props.is_null() {
            return Ok(Self::default());
        }
        serde_json::from_value(props.clone())
            .map_err(|why| Error::new(ErrorKind::Invalid, format!("`{}` was opened with what it can't read: {why}", Self::PLUGIN)))
    }
}

/// Props split: the rest, which says which session they're for, and their `at`, where in it, if
/// they say.
pub fn split_at(props: &Value) -> (Value, Option<Value>) {
    let mut rest = props.clone();
    let at = rest.as_object_mut().and_then(|props| props.remove(AT));
    (rest, at)
}

/// Where in a session its props say to go.
const AT: &str = "at";

/// Whether what a [`Call::DRY`] command is given says to make no change, only say what it would.
pub fn is_dry(input: &Value) -> bool {
    input.get(DRY) == Some(&Value::Bool(true))
}

/// `input`, saying to make no change, only say what it would.
pub fn dry(mut input: Value) -> Value {
    if let Some(input) = input.as_object_mut() {
        input.insert(DRY.into(), Value::Bool(true));
    }
    input
}

/// What says a [`Call::DRY`] command makes no change.
const DRY: &str = "dry";

/// A command an agent may use, as a tool: what it says is told its model.
pub trait Tool: Call<Said = Told> {}

/// A command that says what it does as it goes: each part (`Part::Data`) a `Part`, before what
/// it says once it's done.
pub trait Streams: Call {
    type Part: Serialize + DeserializeOwned;
}

/// What a tool tells the model that used it: its text; a picture it's shown; and the change it
/// made, as a diff.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Told {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
}

impl From<String> for Told {
    fn from(text: String) -> Self {
        Told { text, ..Told::default() }
    }
}

impl From<&str> for Told {
    fn from(text: &str) -> Self {
        Told::from(text.to_string())
    }
}

/// A picture: its type (`image/png`), and its bytes in base64.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub mime: String,
    pub data: String,
}

/// `C`, for its plugin's manifest's `provides`, as a tool agents may use.
pub fn tool<C: Tool>() -> Command {
    Command { hidden: false, ..command::<C>() }
}

/// `C`, for its plugin's manifest's `provides`, for plugins only: described by its type's doc
/// comment, its input by its type's JSON Schema.
pub fn command<C: Call>() -> Command {
    let settings = SchemaSettings::draft07().with(|settings| {
        settings.inline_subschemas = true;
        settings.meta_schema = None;
    });
    let mut input = settings.into_generator().into_root_schema_for::<C>().to_value();
    tidy(&mut input);
    let description = input.as_object_mut().and_then(|schema| schema.remove("description"));
    let name = C::COMMAND.split_once('.').map_or(C::COMMAND, |(_, name)| name);
    Command {
        name: name.into(),
        description: description.and_then(|said| said.as_str().map(str::to_string)).unwrap_or_default(),
        input,
        asks: C::ASKS,
        changes: C::CHANGES,
        dry: C::DRY,
        given: C::GIVEN,
        hidden: true,
    }
}

/// A schema as a model's given it: with no titles; what may be left out not also null; no
/// formats of Rust's numbers; and descriptions' lines run together, as doc comments wrap them.
fn tidy(schema: &mut Value) {
    let Value::Object(schema) = schema else { return };
    schema.remove("title");
    if schema.get("default").is_some_and(Value::is_null) {
        schema.remove("default");
    }
    if schema.get("format").and_then(Value::as_str).is_some_and(|format| ["int", "uint", "float", "double"].iter().any(|rust| format.starts_with(rust))) {
        schema.remove("format");
    }
    if let Some(Value::Array(types)) = schema.get_mut("type") {
        types.retain(|kind| kind != "null");
        if let [only] = &types[..] {
            let only = only.clone();
            schema.insert("type".into(), only);
        }
    }
    not_null(schema);
    if let Some(Value::String(description)) = schema.get_mut("description") {
        *description = unwrapped(description);
    }
    if let Some(Value::Object(properties)) = schema.get_mut("properties") {
        properties.values_mut().for_each(tidy);
    }
    for key in ["items", "additionalProperties"] {
        if let Some(inner) = schema.get_mut(key) {
            tidy(inner);
        }
    }
    for key in ["anyOf", "oneOf", "allOf"] {
        if let Some(Value::Array(each)) = schema.get_mut(key) {
            each.iter_mut().for_each(tidy);
        }
    }
}

/// `anyOf` a schema or null, as what may be left out is: the schema.
fn not_null(schema: &mut Map<String, Value>) {
    let Some(Value::Array(any)) = schema.get("anyOf") else { return };
    let not: Vec<&Value> = any.iter().filter(|one| one.get("type").is_none_or(|kind| kind != "null")).collect();
    let [Value::Object(only)] = not[..] else { return };
    let only = only.clone();
    schema.remove("anyOf");
    for (key, value) in only {
        schema.entry(key).or_insert(value);
    }
}

/// Lines run together, as they would be read: paragraphs kept.
fn unwrapped(text: &str) -> String {
    text.split("\n\n").map(|paragraph| paragraph.split('\n').map(str::trim).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_reads_what_it_is_given_and_says_what_it_cannot() {
        let asked = lsp::Problems::read(serde_json::json!({ "path": "/a.rs" })).unwrap();
        assert_eq!(asked, lsp::Problems { path: "/a.rs".into(), after: 0 });
        let wrong = lsp::Complete::read(serde_json::json!({ "path": "/a.rs" })).unwrap_err();
        assert!(wrong.kind == ErrorKind::Invalid && wrong.message.contains("lsp.complete"));
    }

    #[test]
    fn props_none_given_are_the_defaults_and_what_cant_be_read_is_said() {
        assert_eq!(editor::Opened::read(&Value::Null).unwrap(), editor::Opened::default());
        let at = editor::Opened::read(&serde_json::json!({ "path": "/a.rs", "at": { "line": 2 } })).unwrap();
        assert_eq!(at.at, Some(editor::At { line: 2, character: 0 }));
        assert_eq!(reader::Opened::read(&serde_json::json!({ "path": 3 })).unwrap_err().kind, ErrorKind::Invalid);
    }

    #[test]
    fn at_and_dry_are_the_fields_they_say() {
        let opened = editor::Opened { path: Some("/a.rs".into()), at: Some(editor::At { line: 2, character: 1 }) };
        let (rest, at) = split_at(&serde_json::to_value(&opened).unwrap());
        assert_eq!((rest, at), (serde_json::json!({ "path": "/a.rs" }), Some(serde_json::json!({ "line": 2, "character": 1 }))));
        let passage = reader::Passage { page: 1, quote: "q".into(), glyphs: None };
        let (_, at) = split_at(&serde_json::to_value(reader::Opened { path: Some("/a.pdf".into()), at: Some(passage) }).unwrap());
        assert!(at.is_some());
        let edit = files::Edit { path: "/a".into(), edits: vec![], dry: false };
        let made = dry(serde_json::to_value(&edit).unwrap());
        assert!(is_dry(&made) && files::Edit::read(made).unwrap().dry);
    }

    #[test]
    fn a_command_is_described_by_its_type() {
        let read = tool::<files::Read>();
        assert!(!read.hidden && command::<files::Read>().hidden);
        assert!(tool::<files::Edit>().changes && tool::<files::Edit>().dry && !read.changes);
        assert_eq!(read.name, "read");
        assert!(read.description.starts_with("Read a text file") && !read.description.contains('\n'), "{}", read.description);
        assert_eq!(read.input["required"], serde_json::json!(["path"]));
        assert_eq!(read.input["properties"]["path"]["type"], "string");
        assert_eq!(read.input["properties"]["offset"], serde_json::json!({ "type": "integer", "minimum": 0, "description": "Line to start at (1-indexed)" }));
        let edit = tool::<files::Edit>();
        assert_eq!(edit.input["properties"]["edits"]["items"]["required"], serde_json::json!(["oldText", "newText"]));
        let add = tool::<cards::Add>();
        assert!(add.asks);
        assert_eq!(add.input["properties"]["source"]["type"], "object", "what may be left out isn't also null: {}", add.input);
        assert!(add.input.get("title").is_none() && add.input.get("$schema").is_none());
    }
}

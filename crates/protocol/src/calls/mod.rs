//! The commands tau's own plugins give, typed: what each is given, and what it says. A caller
//! uses one with `tau_sdk::tasks::call`, its plugin reads it with [`Call::read`] and lists it
//! with [`command`]; on the wire, each is its JSON.
//!
//! What a command's given is described by its type: the type's doc comment is the command's
//! description, its fields' are theirs, and its JSON Schema is made from it. Models read
//! them as they are, so they're written for models.

pub mod agent;
pub mod cards;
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
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::{Command, Error, ErrorKind};

/// A command, as what it's given: its name, and what it says.
pub trait Call: Serialize + DeserializeOwned + JsonSchema {
    /// Its name in full: `plugin.command`.
    const COMMAND: &'static str;
    type Said: Serialize + DeserializeOwned;

    /// What a use of it was given, read.
    fn read(input: Value) -> Result<Self, Error> {
        serde_json::from_value(input).map_err(|why| Error::new(ErrorKind::Invalid, format!("`{}` was given what it can't read: {why}", Self::COMMAND)))
    }
}

/// `C`, for its plugin's manifest's `provides`: described by its type's doc comment, its input
/// by its type's JSON Schema.
pub fn command<C: Call>() -> Command {
    let settings = SchemaSettings::draft07().with(|settings| {
        settings.inline_subschemas = true;
        settings.meta_schema = None;
    });
    let mut input = settings.into_generator().into_root_schema_for::<C>().to_value();
    tidy(&mut input);
    let description = input.as_object_mut().and_then(|schema| schema.remove("description"));
    let name = C::COMMAND.split_once('.').map_or(C::COMMAND, |(_, name)| name);
    Command { name: name.into(), description: description.and_then(|said| said.as_str().map(str::to_string)).unwrap_or_default(), input, ..Command::default() }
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
    fn a_command_is_described_by_its_type() {
        let read = command::<files::Read>();
        assert_eq!(read.name, "read");
        assert!(read.description.starts_with("Read a text file") && !read.description.contains('\n'), "{}", read.description);
        assert_eq!(read.input["required"], serde_json::json!(["path"]));
        assert_eq!(read.input["properties"]["path"]["type"], "string");
        assert_eq!(read.input["properties"]["offset"], serde_json::json!({ "type": "integer", "minimum": 0, "description": "Line to start at (1-indexed)" }));
        let edit = command::<files::Edit>();
        assert_eq!(edit.input["properties"]["edits"]["items"]["required"], serde_json::json!(["oldText", "newText"]));
        let add = command::<cards::Add>();
        assert_eq!(add.input["properties"]["source"]["type"], "object", "what may be left out isn't also null: {}", add.input);
        assert!(add.input.get("title").is_none() && add.input.get("$schema").is_none());
    }
}

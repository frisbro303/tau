//! `files`: read, write, edit and list any of the user's files. A path is from home, or
//! absolute; `~/` is home.

use std::path::PathBuf;

use base64::Engine as _;
use serde_json::{Value, json};
use tau_protocol::Command;

use crate::tools::{self, MAX_BYTES, MAX_LINES};
use crate::{Call, Native, command, string};

pub struct Files;

/// `path`, from home.
pub fn path(input: &Value) -> Result<PathBuf, String> {
    let home = std::env::home_dir().unwrap_or_else(|| "/".into());
    Ok(tools::resolve(&home, string(input, "path")?))
}

impl Native for Files {
    fn name(&self) -> &'static str {
        "files"
    }

    fn can(&self) -> &'static str {
        "read, write and change any of your files"
    }

    fn provides(&self) -> Vec<Command> {
        let path = json!({ "type": "string", "description": "Path to the file (from home, or absolute)" });
        let dry = json!({ "type": "boolean", "description": "Only say what it would change, as a diff: nothing's written" });
        vec![
            command(
                "read",
                &format!(
                    "Read a text file, or look at an image (PNG, JPEG, GIF, WebP). Text is cut at {MAX_LINES} lines or {}KB; use offset/limit for more. \
                     With whole: the text whole, uncut; with bytes: the file's bytes, in base64.",
                    MAX_BYTES / 1024
                ),
                json!({ "type": "object", "properties": {
                    "path": path,
                    "offset": { "type": "integer", "description": "Line to start at (1-indexed)" },
                    "limit": { "type": "integer", "description": "Most lines to read" },
                    "whole": { "type": "boolean" },
                    "bytes": { "type": "boolean" }
                }, "required": ["path"] }),
            ),
            command(
                "write",
                "Write a file, creating it and its folders if need be, or replacing it (or, with append, adding to its end).",
                json!({ "type": "object", "properties": {
                    "path": path,
                    "content": { "type": "string" },
                    "append": { "type": "boolean" },
                    "dry": dry
                }, "required": ["path", "content"] }),
            ),
            command(
                "edit",
                "Edit a file by exact replacement. Each oldText must match exactly once in the original file; edits must not overlap.",
                json!({ "type": "object", "properties": {
                    "path": path,
                    "edits": { "type": "array", "items": { "type": "object", "properties": {
                        "oldText": { "type": "string" },
                        "newText": { "type": "string" }
                    }, "required": ["oldText", "newText"] } },
                    "dry": dry
                }, "required": ["path", "edits"] }),
            ),
            command(
                "list",
                "What's in a folder: each file's name, whether it's a folder, and when it last changed (milliseconds since 1970).",
                json!({ "type": "object", "properties": { "path": path }, "required": ["path"] }),
            ),
        ]
    }

    fn call(&self, call: Call) -> Result<Value, String> {
        let input = &call.input;
        let path = path(input)?;
        match call.command {
            "read" if input["bytes"] == true => {
                let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(json!(base64::engine::general_purpose::STANDARD.encode(bytes)))
            }
            "read" if input["whole"] == true => std::fs::read_to_string(&path).map(Value::String).map_err(|e| format!("{}: {e}", path.display())),
            "read" => match tools::look(&path) {
                Some(looked) => {
                    let (text, picture) = looked?;
                    Ok(json!({ "text": text, "image": { "mime": picture.mime, "data": picture.data } }))
                }
                None => tools::read(&path, input["offset"].as_u64(), input["limit"].as_u64()).map(Value::String),
            },
            "write" | "edit" => {
                let after = match call.command {
                    "write" if input["append"] == true => {
                        let had = std::fs::read_to_string(&path).unwrap_or_default();
                        format!("{had}{}", string(input, "content")?)
                    }
                    "write" => string(input, "content")?.to_string(),
                    _ => {
                        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        tools::edited(&text, input["edits"].as_array().ok_or("missing `edits`")?)?.0
                    }
                };
                if input["dry"] == true {
                    return Ok(json!({ "text": "", "diff": tools::proposed(&path, &after) }));
                }
                let before = tools::before(&path);
                let said = match call.command {
                    "write" if input["append"] == true => append(&path, string(input, "content")?)?,
                    "write" => tools::write(&path, &after)?,
                    _ => tools::edit(&path, input["edits"].as_array().ok_or("missing `edits`")?)?,
                };
                Ok(json!({ "text": said, "diff": before.and_then(|before| tools::diff(&path, &before)) }))
            }
            "list" => listed(&path).map(|files| json!(files)).map_err(|e| format!("{}: {e}", path.display())),
            other => Err(format!("there's no command `files.{other}`")),
        }
    }

    fn summary(&self, command: &str, input: &Value) -> String {
        let s = |k: &str| input[k].as_str().unwrap_or_default().to_string();
        match (command, input["offset"].as_u64(), input["limit"].as_u64()) {
            ("read", None, None) | ("write" | "edit" | "list", ..) => s("path"),
            ("read", from, limit) => format!("{} :{}{}", s("path"), from.unwrap_or(1), limit.map(|l| format!("+{l}")).unwrap_or_default()),
            _ => crate::first_string(input),
        }
    }
}

fn append(path: &std::path::Path, text: &str) -> Result<String, String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(format!("Added {} bytes to {}", text.len(), path.display()))
}

/// What's in `folder`, by name.
fn listed(folder: &std::path::Path) -> std::io::Result<Vec<tau_protocol::File>> {
    let mut files = vec![];
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(meta) = entry.metadata() else { continue };
        let modified = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |since| since.as_millis() as u64);
        files.push(tau_protocol::File { name: entry.file_name().to_string_lossy().into_owned(), folder: meta.is_dir(), modified });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    fn call(command: &str, input: Value) -> Result<Value, String> {
        Files.call(Call { caller: 1, command, input, stop: &AtomicBool::new(false), data: &|_| {} })
    }

    #[test]
    fn a_file_is_written_added_to_read_whole_and_listed() {
        let dir = std::env::temp_dir().join(format!("tau-files-{}", std::process::id()));
        let file = dir.join("a.txt").to_string_lossy().into_owned();
        call("write", json!({ "path": file, "content": "one\n" })).unwrap();
        let added = call("write", json!({ "path": file, "content": "two\n", "append": true })).unwrap();
        assert!(added["diff"].as_str().unwrap().contains("+two"));
        assert_eq!(call("read", json!({ "path": file, "whole": true })).unwrap(), "one\ntwo\n");
        let dry = call("edit", json!({ "path": file, "edits": [{ "oldText": "one", "newText": "1" }], "dry": true })).unwrap();
        assert!(dry["diff"].as_str().unwrap().contains("+1"));
        assert_eq!(call("read", json!({ "path": file, "whole": true })).unwrap(), "one\ntwo\n", "a dry run changes nothing");
        let listed = call("list", json!({ "path": dir.to_string_lossy() })).unwrap();
        assert_eq!(listed[0]["name"], "a.txt");
        std::fs::remove_dir_all(dir).ok();
    }
}

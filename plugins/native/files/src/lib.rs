//! `files`, a plugin built into tau: read, write, edit and list any of the user's files. A path
//! is from home, or absolute; `~/` is home. Each use is answered at once.

mod tools;

use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::{Value, json};
use tau_protocol::calls::files::{Edit, List, Read, Write};
use tau_protocol::calls::{Call, Told};
use tau_protocol::{Cmd, Error, Manifest, Msg, View};
use tau_sdk::{App, Started, command, tool};

use tools::unreadable;

pub struct Files;

impl App for Files {
    type Saved = ();

    fn manifest() -> Manifest {
        let provides = vec![tool::<Read>(), tool::<Write>(), tool::<Edit>(), command::<List>()];
        Manifest { about: "read, write and change any of your files".into(), provides, ..tau_sdk::manifest("files") }
    }

    fn init(_: Started<()>) -> (Self, Vec<Cmd>) {
        (Files, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, .. } => vec![tau_sdk::done(call, used(&command, input))],
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

/// What a use of `command` says.
fn used(command: &str, input: Value) -> Result<Value, Error> {
    match command {
        "read" => read(Read::read(input)?).map(|told| json!(told)),
        "write" => write(Write::read(input)?).map(|told| json!(told)),
        "edit" => edit(Edit::read(input)?).map(|told| json!(told)),
        "list" => {
            let path = path(&List::read(input)?.path);
            Ok(json!(listed(&path).map_err(unreadable(&path))?))
        }
        other => Err(Error::no_command("files", other)),
    }
}

/// `path`, from home.
fn path(path: &str) -> PathBuf {
    let home = std::env::home_dir().unwrap_or_else(|| "/".into());
    tools::resolve(&home, path)
}

fn read(read: Read) -> Result<Told, Error> {
    let path = path(&read.path);
    if read.bytes {
        let bytes = std::fs::read(&path).map_err(unreadable(&path))?;
        return Ok(Told::from(base64::engine::general_purpose::STANDARD.encode(bytes)));
    }
    if read.whole {
        return Ok(Told::from(std::fs::read_to_string(&path).map_err(unreadable(&path))?));
    }
    match tools::look(&path) {
        Some(looked) => {
            let (text, image) = looked?;
            Ok(Told { text, image: Some(image), diff: None })
        }
        None => Ok(Told::from(tools::read(&path, read.offset, read.limit)?)),
    }
}

fn write(write: Write) -> Result<Told, Error> {
    let path = path(&write.path);
    let after = match write.append {
        true => format!("{}{}", std::fs::read_to_string(&path).unwrap_or_default(), write.content),
        false => write.content.clone(),
    };
    if write.dry {
        return Ok(proposed(&path, &after));
    }
    let before = tools::before(&path);
    let text = match write.append {
        true => append(&path, &write.content)?,
        false => tools::write(&path, &after)?,
    };
    Ok(Told { text, image: None, diff: changed(&path, before) })
}

fn edit(edit: Edit) -> Result<Told, Error> {
    let path = path(&edit.path);
    if edit.dry {
        let text = std::fs::read_to_string(&path).map_err(unreadable(&path))?;
        return Ok(proposed(&path, &tools::edited(&text, &edit.edits)?.0));
    }
    let before = tools::before(&path);
    let text = tools::edit(&path, &edit.edits)?;
    Ok(Told { text, image: None, diff: changed(&path, before) })
}

/// What writing `after` to `path` would change, with nothing written.
fn proposed(path: &Path, after: &str) -> Told {
    Told { text: String::new(), image: None, diff: tools::proposed(path, after) }
}

/// What's changed in `path` since it was `before`.
fn changed(path: &Path, before: Option<String>) -> Option<String> {
    before.and_then(|before| tools::diff(path, &before))
}

fn append(path: &Path, text: &str) -> Result<String, String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(format!("Added {} bytes to {}", text.len(), path.display()))
}

/// What's in `folder`, by name.
fn listed(folder: &Path) -> std::io::Result<Vec<tau_protocol::File>> {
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
    use super::*;

    fn call(command: &str, input: Value) -> Result<Value, Error> {
        let mut said = Files.update(Msg::Used { call: 7, command: command.into(), input, caller: 1, given: None }, 0);
        match said.pop() {
            Some(Cmd::Reply { call: 7, part: tau_protocol::Part::Done(said) }) => said,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_file_is_written_added_to_read_whole_and_listed() {
        let dir = std::env::temp_dir().join(format!("tau-files-{}", std::process::id()));
        let file = dir.join("a.txt").to_string_lossy().into_owned();
        call("write", json!({ "path": file, "content": "one\n" })).unwrap();
        let added = call("write", json!({ "path": file, "content": "two\n", "append": true })).unwrap();
        assert!(added["diff"].as_str().unwrap().contains("+two"));
        assert_eq!(call("read", json!({ "path": file, "whole": true })).unwrap()["text"], "one\ntwo\n");
        let dry = call("edit", json!({ "path": file, "edits": [{ "oldText": "one", "newText": "1" }], "dry": true })).unwrap();
        assert!(dry["diff"].as_str().unwrap().contains("+1"));
        assert_eq!(call("read", json!({ "path": file, "whole": true })).unwrap()["text"], "one\ntwo\n", "a dry run changes nothing");
        let missing = dir.join("none.txt").to_string_lossy().into_owned();
        assert_eq!(call("read", json!({ "path": missing })).unwrap_err().kind, tau_protocol::ErrorKind::NotFound);
        assert_eq!(call("read", json!({ "path": missing, "whole": true })).unwrap_err().kind, tau_protocol::ErrorKind::NotFound);
        let listed = call("list", json!({ "path": dir.to_string_lossy() })).unwrap();
        assert_eq!(listed[0]["name"], "a.txt");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reading_says_how_much_is_read_at_once() {
        let said = format!("{} lines or {}KB", tools::MAX_LINES, tools::MAX_BYTES / 1024);
        assert!(tool::<Read>().description.contains(&said), "{said}");
    }
}

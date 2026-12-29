//! The servers: one per language and project, started the first time it's asked and kept as
//! long as the plugin. [`Servers::hover`] asks one what a word in a file is: its signature and
//! docs, as Markdown; [`Servers::hover_symbol`], what a name in code with no file is, looked for
//! in the projects of files near.

use std::collections::{HashMap, HashSet};

use std::path::{Path, PathBuf};

use std::sync::atomic::Ordering;

use std::sync::{Arc, Mutex};

use std::time::Duration;

use serde_json::{Value, json};

use crate::languages::*;
use crate::server::*;

pub(crate) const STARTING: Duration = Duration::from_secs(60);

pub(crate) const ASKING: Duration = Duration::from_secs(8);

/// What a server found wrong in a file, told as it says it, with the text it found it in.
pub type Heard = Arc<dyn Fn(PathBuf, Vec<Diagnostic>, String) + Send + Sync>;

/// The servers, by language and project: each running, or why it couldn't be started.
type Running = HashMap<(String, PathBuf), Result<Arc<Server>, String>>;

/// The servers running, and who's told what they find wrong.
#[derive(Clone)]
pub struct Servers {
    running: Arc<Mutex<Running>>,
    heard: Heard,
}

impl Servers {
    pub fn new(heard: impl Fn(PathBuf, Vec<Diagnostic>, String) + Send + Sync + 'static) -> Self {
        Self { running: Arc::default(), heard: Arc::new(heard) }
    }

    /// What the word `word` near character `column` (counted from 0) of line `line` (from 1) of
    /// `path` is, as its language server says: Markdown, or why there's nothing. With no server
    /// for it, nothing.
    pub fn hover(&self, path: &Path, line: usize, column: usize, word: &str, editing: bool) -> Result<Option<Hovered>, String> {
        let path = resolve(path);
        let Some(language) = language_of(&path).filter(|language| installed(language)) else { return Ok(None) };
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let server = self.server(language, &path)?;
        let edited = server.opened.lock().unwrap_or_else(|e| e.into_inner()).get(&path).map(|(_, text)| text.clone()).filter(|_| editing);
        let text = edited.clone().unwrap_or(text);
        let row = line.checked_sub(1).ok_or("no line 0")?;
        let lines: Vec<&str> = text.lines().collect();
        let row = line_with(&lines, row, word).ok_or("past the end of the file")?;
        let character = utf16_column(lines[row], nearest(lines[row], word, column));
        if edited.is_none() {
            server.sync(&path, &text)?;
        }
        let reading = || Hovered { markdown: format!("_{} is still reading the project…_", server.language), settled: false };
        let params = json!({ "textDocument": { "uri": uri(&path) }, "position": { "line": row, "character": character } });
        for _ in 0..3 {
            match server.ask("textDocument/hover", params.clone()) {
                Err(why) if why.contains("content modified") => std::thread::sleep(Duration::from_millis(300)),
                Err(why) => return Err(why),
                Ok(asked) => {
                    return match markdown(&asked["contents"]) {
                        Some(found) => Ok(Some(Hovered { markdown: found, settled: true })),
                        None if server.working.load(Ordering::SeqCst) > 0 => Ok(Some(reading())),
                        None => Ok(None),
                    };
                }
            }
        }
        Ok(Some(reading()))
    }
}

/// What a word is, as its server says: Markdown; not `settled` if it's still reading the project.
#[derive(Clone, Debug, PartialEq)]
pub struct Hovered {
    pub markdown: String,
    pub settled: bool,
}

/// What a server finds wrong in a file: lines from 0, UTF-16 units along.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub from: (usize, usize),
    pub to: (usize, usize),
    pub error: bool,
    pub message: String,
}

/// Whether there's a server for files like `path`, installed or not.
pub fn has_server(path: &Path) -> bool {
    language_of(&resolve(path)).is_some()
}

impl Servers {
    /// `path` as it is now, `text`, to its server.
    pub fn edit(&self, path: &Path, text: &str) -> Result<(), String> {
        let path = resolve(path);
        let language = language_of(&path).ok_or("no language server for this kind of file")?;
        self.server(language, &path)?.sync(&path, text)
    }
}

impl Servers {
    /// The text its server has of `path`, if it was sent one.
    pub fn synced(&self, path: &Path) -> Option<String> {
        let path = resolve(path);
        let language = language_of(&path)?;
        let key = (language.id.to_string(), root(language, &path));
        let server = self.running.lock().unwrap_or_else(|e| e.into_inner()).get(&key)?.clone().ok()?;
        let opened = server.opened.lock().unwrap_or_else(|e| e.into_inner());
        opened.get(&path).map(|(_, text)| text.clone())
    }
}

impl Servers {
    pub fn definition(&self, path: &Path, line: usize, character: usize) -> Result<Option<(PathBuf, usize, usize)>, String> {
        let path = resolve(path);
        let language = language_of(&path).ok_or("no language server for this kind of file")?;
        let server = self.server(language, &path)?;
        let params = json!({ "textDocument": { "uri": uri(&path) }, "position": { "line": line, "character": character } });
        let found = server.ask("textDocument/definition", params)?;
        let first = match &found {
            Value::Array(all) => all.first().cloned(),
            Value::Null => None,
            one => Some(one.clone()),
        };
        let Some(location) = first else { return Ok(None) };
        let uri = location["uri"].as_str().or(location["targetUri"].as_str()).unwrap_or_default();
        let range = if location["targetSelectionRange"].is_object() { &location["targetSelectionRange"] } else { &location["range"] };
        let at = |key: &str| range["start"][key].as_u64().unwrap_or(0) as usize;
        Ok(path_of(uri).map(|file| (file, at("line"), at("character"))))
    }
}

/// What could be typed at a place, as its language server says.
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub label: String,
    /// What accepting it puts in, from `from` (if the server says where it starts) to the cursor.
    pub insert: String,
    pub from: Option<(usize, usize)>,
    pub detail: String,
    /// What's typed is matched against.
    pub filter: String,
}

impl Servers {
    /// What could be typed at `line` (from 0) and `character` (UTF-16 units) in `path`, its text
    /// `text` now: the server's order, at most a few hundred.
    pub fn complete(&self, path: &Path, text: &str, line: usize, character: usize) -> Result<Vec<Completion>, String> {
        let path = resolve(path);
        let language = language_of(&path).ok_or("no language server for this kind of file")?;
        self.edit(&path, text)?;
        let server = self.server(language, &path)?;
        let params = json!({ "textDocument": { "uri": uri(&path) }, "position": { "line": line, "character": character }, "context": { "triggerKind": 1 } });
        let found = server.ask("textDocument/completion", params)?;
        let items = match &found {
            Value::Array(items) => items.clone(),
            Value::Object(list) => list.get("items").and_then(Value::as_array).cloned().unwrap_or_default(),
            _ => vec![],
        };
        let mut items: Vec<(String, Completion)> = items
            .iter()
            .map(|item| {
                let label = item["label"].as_str().unwrap_or_default().to_string();
                let edit = &item["textEdit"];
                let insert = edit["newText"].as_str().or(item["insertText"].as_str()).unwrap_or(&label).to_string();
                let range = if edit["range"].is_object() { &edit["range"] } else { &edit["replace"] };
                let from = range["start"]["line"].as_u64().map(|line| (line as usize, range["start"]["character"].as_u64().unwrap_or(0) as usize));
                let detail = item["labelDetails"]["detail"].as_str().or(item["detail"].as_str()).unwrap_or_default().to_string();
                let filter = item["filterText"].as_str().unwrap_or(&label).to_string();
                let sort = item["sortText"].as_str().unwrap_or(&label).to_string();
                (sort, Completion { label, insert, from, detail, filter })
            })
            .collect();
        items.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(items.into_iter().map(|(_, item)| item).take(400).collect())
    }
}

/// What a server's `publishDiagnostics` says is wrong, and in which file.
pub(crate) fn diagnostics(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let path = params["uri"].as_str().and_then(path_of)?;
    let at = |position: &Value| (position["line"].as_u64().unwrap_or(0) as usize, position["character"].as_u64().unwrap_or(0) as usize);
    let found: Vec<Diagnostic> = params["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|found| found["severity"].as_u64().is_none_or(|severity| severity <= 2))
        .map(|found| Diagnostic {
            from: at(&found["range"]["start"]),
            to: at(&found["range"]["end"]),
            error: found["severity"].as_u64().is_none_or(|severity| severity == 1),
            message: found["message"].as_str().unwrap_or_default().to_string(),
        })
        .collect();
    Some((path, found))
}

/// Line `row`, if `word` is on it or nowhere near; else the nearest line it's on (the file
/// may have changed since the code was shown).
pub(crate) fn line_with(lines: &[&str], row: usize, word: &str) -> Option<usize> {
    let row = row.min(lines.len().checked_sub(1)?);
    let has = |at: usize| lines.get(at).is_some_and(|line| has_word(line, word));
    if word.is_empty() || has(row) {
        return Some(row);
    }
    (1..=NEAR).flat_map(|d| [row.checked_sub(d), Some(row + d)]).flatten().find(|&at| has(at)).or(Some(row))
}

pub(crate) const NEAR: usize = 40;

pub(crate) fn has_word(line: &str, word: &str) -> bool {
    let at = nearest(line, word, 0);
    line.chars().skip(at).take(word.chars().count()).eq(word.chars())
}

impl Servers {
    /// What the name `word` is, in code with no file (in `lang`, if it's said): found by the
    /// language servers of the projects of the files `near` (the nearest first), then asked about
    /// where it's made.
    pub fn hover_symbol(&self, word: &str, lang: Option<&str>, near: &[PathBuf]) -> Result<Option<Hovered>, String> {
        let wanted = lang.filter(|lang| !lang.trim().is_empty()).map(|lang| language_named(lang).ok_or("no language server for this language"));
        let wanted = wanted.transpose()?;
        let mut asked = HashSet::new();
        for path in near.iter().map(|path| resolve(path)) {
            let Some(language) = language_of(&path) else { continue };
            if wanted.is_some_and(|wanted| wanted.id != language.id) || !asked.insert((language.id, root(language, &path))) {
                continue;
            }
            let Ok(server) = self.server(language, &path) else { continue };
            let Some((file, line)) = server.find(word)? else { continue };
            return self.hover(&file, line + 1, 0, word, false);
        }
        Ok(None)
    }
}

pub(crate) fn utf16_column(line: &str, chars: usize) -> usize {
    line.chars().take(chars).map(char::len_utf16).sum()
}

pub(crate) fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

impl Servers {
    fn server(&self, language: &'static Language, path: &Path) -> Result<Arc<Server>, String> {
        let root = root(language, path);
        let key = (language.id.to_string(), root.clone());
        let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
        running.entry(key).or_insert_with(|| start(language, &root, self.heard.clone())).clone()
    }
}

pub(crate) fn path_of(uri: &str) -> Option<PathBuf> {
    let encoded = uri.strip_prefix("file://")?.as_bytes();
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut at = 0;
    while at < encoded.len() {
        let hex = encoded.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match (encoded[at], hex) {
            (b'%', Some(byte)) => {
                bytes.push(byte);
                at += 3;
            }
            (byte, _) => {
                bytes.push(byte);
                at += 1;
            }
        }
    }
    Some(PathBuf::from(String::from_utf8(bytes).ok()?))
}

/// A hover's contents as Markdown: markup, a marked string, or a list of them.
pub(crate) fn markdown(contents: &Value) -> Option<String> {
    let text = match contents {
        Value::String(text) => text.clone(),
        Value::Object(object) if object.contains_key("language") => {
            format!("```{}\n{}\n```", object["language"].as_str().unwrap_or(""), object["value"].as_str().unwrap_or(""))
        }
        Value::Object(object) => object.get("value").and_then(Value::as_str).unwrap_or("").to_string(),
        Value::Array(parts) => parts.iter().filter_map(markdown).collect::<Vec<_>>().join("\n\n"),
        _ => String::new(),
    };
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

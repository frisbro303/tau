//! Language servers, for what's under the mouse in code tau shows: rust-analyzer for Rust,
//! clangd for C, and so on, whichever are installed. One runs per language and project, started
//! the first time it's asked and kept till tau ends. [`hover`] asks one what a word in a file is:
//! its signature and docs, as Markdown; [`hover_symbol`], what a name in code with no file is,
//! looked for in the projects of files [`seen`] (code tau showed from them).

use std::collections::{HashMap, HashSet};

use std::path::{Path, PathBuf};

use std::sync::atomic::Ordering;

use std::sync::{Arc, Mutex, OnceLock};

use std::time::Duration;

use serde_json::{Value, json};

mod languages;
mod server;
#[cfg(test)]
mod tests;

use languages::*;
use server::*;

const STARTING: Duration = Duration::from_secs(60);

const ASKING: Duration = Duration::from_secs(8);

type Servers = Mutex<HashMap<(String, PathBuf), Result<Arc<Server>, String>>>;

fn servers() -> &'static Servers {
    static SERVERS: OnceLock<Servers> = OnceLock::new();
    SERVERS.get_or_init(Default::default)
}

/// What the word `word` near character `column` (counted from 0) of line `line` (from 1) of
/// `path` is, as its language server says: Markdown, or why there's nothing. With no server
/// for it, nothing.
pub fn hover(path: &Path, line: usize, column: usize, word: &str) -> Result<Option<String>, String> {
    let path = resolve(path);
    let Some(language) = language_of(&path).filter(|language| installed(language)) else { return Ok(None) };
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let server = server(language, &path)?;
    let edited = server.opened.lock().unwrap_or_else(|e| e.into_inner()).get(&path).map(|(_, text)| text.clone()).filter(|_| editing(&path));
    let text = edited.clone().unwrap_or(text);
    let row = line.checked_sub(1).ok_or("no line 0")?;
    let lines: Vec<&str> = text.lines().collect();
    let row = line_with(&lines, row, word).ok_or("past the end of the file")?;
    let character = utf16_column(lines[row], nearest(lines[row], word, column));
    if edited.is_none() {
        server.sync(&path, &text)?;
    }
    let reading = || format!("_{} is still reading the project…_", server.language);
    let params = json!({ "textDocument": { "uri": uri(&path) }, "position": { "line": row, "character": character } });
    for _ in 0..3 {
        match server.ask("textDocument/hover", params.clone()) {
            Err(why) if why.contains("content modified") => std::thread::sleep(Duration::from_millis(300)),
            Err(why) => return Err(why),
            Ok(asked) => {
                return match markdown(&asked["contents"]) {
                    Some(found) => Ok(Some(found)),
                    None if server.working.load(Ordering::SeqCst) > 0 => Ok(Some(reading())),
                    None => Ok(None),
                };
            }
        }
    }
    Ok(Some(reading()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub from: (usize, usize),
    pub to: (usize, usize),
    pub error: bool,
    pub message: String,
}

type Noticed = Box<dyn Fn() + Send + Sync>;

fn diagnosed() -> &'static Mutex<HashMap<PathBuf, Vec<Diagnostic>>> {
    static DIAGNOSED: OnceLock<Mutex<HashMap<PathBuf, Vec<Diagnostic>>>> = OnceLock::new();
    DIAGNOSED.get_or_init(Default::default)
}

fn edited_files() -> &'static Mutex<HashSet<PathBuf>> {
    static EDITED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    EDITED.get_or_init(Default::default)
}

fn editing(path: &Path) -> bool {
    edited_files().lock().unwrap_or_else(|e| e.into_inner()).contains(path)
}

static NOTICED: OnceLock<Noticed> = OnceLock::new();

pub fn on_diagnostics(noticed: impl Fn() + Send + Sync + 'static) {
    let _ = NOTICED.set(Box::new(noticed));
}

pub fn has_server(path: &Path) -> bool {
    language_of(&resolve(path)).is_some()
}

pub fn edit(path: &Path, text: &str) -> Result<(), String> {
    let path = resolve(path);
    let language = language_of(&path).ok_or("no language server for this kind of file")?;
    edited_files().lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone());
    server(language, &path)?.sync(&path, text)
}

pub fn release(path: &Path) {
    edited_files().lock().unwrap_or_else(|e| e.into_inner()).remove(&resolve(path));
}

pub fn diagnostics(path: &Path) -> Vec<Diagnostic> {
    diagnosed().lock().unwrap_or_else(|e| e.into_inner()).get(&resolve(path)).cloned().unwrap_or_default()
}

pub fn definition(path: &Path, line: usize, character: usize) -> Result<Option<(PathBuf, usize, usize)>, String> {
    let path = resolve(path);
    let language = language_of(&path).ok_or("no language server for this kind of file")?;
    let server = server(language, &path)?;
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

/// What could be typed at `line` (from 0) and `character` (UTF-16 units) in `path`, its text
/// `text` now: the server's order, at most a few hundred.
pub fn complete(path: &Path, text: &str, line: usize, character: usize) -> Result<Vec<Completion>, String> {
    let path = resolve(path);
    let language = language_of(&path).ok_or("no language server for this kind of file")?;
    edit(&path, text)?;
    let server = server(language, &path)?;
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

fn heard_diagnostics(params: &Value) {
    let Some(path) = params["uri"].as_str().and_then(path_of) else { return };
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
    diagnosed().lock().unwrap_or_else(|e| e.into_inner()).insert(path, found);
    if let Some(noticed) = NOTICED.get() {
        noticed();
    }
}

/// Line `row`, if `word` is on it or nowhere near; else the nearest line it's on (the file
/// may have changed since the code was shown).
fn line_with(lines: &[&str], row: usize, word: &str) -> Option<usize> {
    let row = row.min(lines.len().checked_sub(1)?);
    let has = |at: usize| lines.get(at).is_some_and(|line| has_word(line, word));
    if word.is_empty() || has(row) {
        return Some(row);
    }
    (1..=NEAR).flat_map(|d| [row.checked_sub(d), Some(row + d)]).flatten().find(|&at| has(at)).or(Some(row))
}

const NEAR: usize = 40;

fn has_word(line: &str, word: &str) -> bool {
    let at = nearest(line, word, 0);
    line.chars().skip(at).take(word.chars().count()).eq(word.chars())
}

fn seen_files() -> &'static Mutex<Vec<PathBuf>> {
    static SEEN: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

const MOST_SEEN: usize = 64;

/// Code from `path` was shown: its project is where names in code without a file are looked for.
pub fn seen(path: &str) {
    let path = resolve(Path::new(path));
    if language_of(&path).is_none() {
        return;
    }
    let mut seen = seen_files().lock().unwrap_or_else(|e| e.into_inner());
    if seen.first() == Some(&path) {
        return;
    }
    seen.retain(|was| *was != path);
    seen.insert(0, path);
    seen.truncate(MOST_SEEN);
}

/// What the name `word` is, in code with no file (in `lang`, if it's said): found by the
/// language servers of the projects code was last shown from, then asked about where it's made.
pub fn hover_symbol(word: &str, lang: Option<&str>) -> Result<Option<String>, String> {
    let wanted = lang.filter(|lang| !lang.trim().is_empty()).map(|lang| language_named(lang).ok_or("no language server for this language"));
    let wanted = wanted.transpose()?;
    let seen = seen_files().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut asked = HashSet::new();
    for path in seen {
        let Some(language) = language_of(&path) else { continue };
        if wanted.is_some_and(|wanted| wanted.id != language.id) || !asked.insert((language.id, root(language, &path))) {
            continue;
        }
        let Ok(server) = server(language, &path) else { continue };
        let Some((file, line)) = server.find(word)? else { continue };
        return hover(&file, line + 1, 0, word);
    }
    Ok(None)
}

fn utf16_column(line: &str, chars: usize) -> usize {
    line.chars().take(chars).map(char::len_utf16).sum()
}

fn uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for byte in path.to_string_lossy().bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn server(language: &'static Language, path: &Path) -> Result<Arc<Server>, String> {
    let root = root(language, path);
    let key = (language.id.to_string(), root.clone());
    let mut servers = servers().lock().unwrap_or_else(|e| e.into_inner());
    servers.entry(key).or_insert_with(|| start(language, &root)).clone()
}

fn path_of(uri: &str) -> Option<PathBuf> {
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
fn markdown(contents: &Value) -> Option<String> {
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

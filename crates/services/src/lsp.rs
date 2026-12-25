//! Language servers, for what's under the mouse in code tau shows: rust-analyzer for Rust,
//! clangd for C, and so on, whichever are installed. One runs per language and project, started
//! the first time it's asked and kept till tau ends. [`hover`] asks one what a word in a file is:
//! its signature and docs, as Markdown; [`hover_symbol`], what a name in code with no file is,
//! looked for in the projects of files [`seen`] (code tau showed from them).

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

const STARTING: Duration = Duration::from_secs(60);
const ASKING: Duration = Duration::from_secs(8);

struct Language {
    id: &'static str,
    extensions: &'static [&'static str],
    servers: &'static [&'static [&'static str]],
    roots: &'static [&'static str],
}

const LANGUAGES: &[Language] = &[
    Language { id: "rust", extensions: &["rs"], servers: &[&["rust-analyzer"]], roots: &["Cargo.toml"] },
    Language {
        id: "cpp",
        extensions: &["c", "h", "cc", "cpp", "cxx", "hpp", "hh", "m", "mm"],
        servers: &[&["clangd"]],
        roots: &["compile_commands.json", "compile_flags.txt", ".clangd", ".git"],
    },
    Language { id: "swift", extensions: &["swift"], servers: &[&["sourcekit-lsp"]], roots: &["Package.swift", ".git"] },
    Language {
        id: "python",
        extensions: &["py", "pyi"],
        servers: &[&["basedpyright-langserver", "--stdio"], &["pyright-langserver", "--stdio"], &["pylsp"]],
        roots: &["pyproject.toml", "setup.py", "setup.cfg", ".git"],
    },
    Language {
        id: "typescript",
        extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs"],
        servers: &[&["typescript-language-server", "--stdio"]],
        roots: &["tsconfig.json", "jsconfig.json", "package.json", ".git"],
    },
    Language { id: "go", extensions: &["go"], servers: &[&["gopls"]], roots: &["go.mod", ".git"] },
    Language { id: "typst", extensions: &["typ"], servers: &[&["tinymist"]], roots: &[".git"] },
    Language { id: "lean", extensions: &["lean"], servers: &[&["lake", "serve"]], roots: &["lakefile.lean", "lakefile.toml", "lean-toolchain"] },
];

struct Server {
    stdin: Mutex<ChildStdin>,
    asked: Mutex<HashMap<i64, Sender<Result<Value, String>>>>,
    next: AtomicI64,
    opened: Mutex<HashMap<PathBuf, (i64, String)>>,
    working: AtomicUsize,
    settings: Value,
    language: &'static str,
}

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

/// The language a code block's `lang` names: its id, an extension, or a common name.
fn language_named(lang: &str) -> Option<&'static Language> {
    let lang = lang.trim().to_ascii_lowercase();
    let lang = match lang.as_str() {
        "c++" => "cpp",
        "javascript" => "js",
        "objc" | "objective-c" => "m",
        "golang" => "go",
        other => other,
    };
    LANGUAGES.iter().find(|language| language.id == lang || language.extensions.contains(&lang))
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

fn resolve(path: &Path) -> PathBuf {
    let home = || std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    match path.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) if path.is_relative() => home().join(path),
        Err(_) => path.to_path_buf(),
    }
}

fn language_of(path: &Path) -> Option<&'static Language> {
    let extension = path.extension()?.to_str()?;
    LANGUAGES.iter().find(|language| language.extensions.contains(&extension))
}

/// Where `word` starts in `line`, of its places the nearest `column`; `column` if it isn't there.
fn nearest(line: &str, word: &str, column: usize) -> usize {
    let chars: Vec<char> = line.chars().collect();
    let wanted: Vec<char> = word.chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    if wanted.is_empty() || wanted.len() > chars.len() {
        return column.min(chars.len());
    }
    let starts = (0..=chars.len() - wanted.len()).filter(|&at| {
        chars[at..at + wanted.len()] == wanted[..] && (at == 0 || !ident(chars[at - 1])) && chars.get(at + wanted.len()).is_none_or(|&c| !ident(c))
    });
    starts.min_by_key(|&at| (at as isize - column as isize).unsigned_abs()).unwrap_or(column.min(chars.len()))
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

/// The folder a project's in: for Rust the outermost Cargo.toml with a workspace, or else the
/// nearest of the language's markers.
fn root(language: &Language, path: &Path) -> PathBuf {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let has = |dir: &Path, marker: &str| dir.join(marker).exists();
    if language.id == "rust"
        && let Some(workspace) = folder.ancestors().filter(|dir| std::fs::read_to_string(dir.join("Cargo.toml")).is_ok_and(|toml| toml.contains("[workspace]"))).last()
    {
        return workspace.to_path_buf();
    }
    language
        .roots
        .iter()
        .find_map(|marker| folder.ancestors().find(|dir| has(dir, marker)))
        .unwrap_or(folder)
        .to_path_buf()
}

fn found(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&crate::claude::login_path()).map(|dir| dir.join(program)).find(|path| path.is_file())
}

fn installed(language: &Language) -> bool {
    language.servers.iter().any(|command| found(command[0]).is_some())
}

fn server(language: &'static Language, path: &Path) -> Result<Arc<Server>, String> {
    let root = root(language, path);
    let key = (language.id.to_string(), root.clone());
    let mut servers = servers().lock().unwrap_or_else(|e| e.into_inner());
    servers.entry(key).or_insert_with(|| start(language, &root)).clone()
}

fn start(language: &'static Language, root: &Path) -> Result<Arc<Server>, String> {
    let (program, args) = language
        .servers
        .iter()
        .find_map(|command| Some((found(command[0])?, &command[1..])))
        .ok_or_else(|| format!("no language server for {} is installed ({})", language.id, language.servers.iter().map(|c| c[0]).collect::<Vec<_>>().join(", ")))?;
    let settings = match language.id {
        "rust" => json!({ "workspace": { "symbol": { "search": { "kind": "all_symbols", "limit": 256 } } } }),
        _ => Value::Null,
    };
    let mut child = Command::new(&program)
        .args(args)
        .current_dir(root)
        .env("PATH", crate::claude::login_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", program.display()))?;
    crate::reaper::watch(child.id() as i32);
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let server = Arc::new(Server {
        stdin: Mutex::new(child.stdin.take().ok_or("no stdin")?),
        asked: Mutex::new(HashMap::new()),
        next: AtomicI64::new(1),
        opened: Mutex::new(HashMap::new()),
        working: AtomicUsize::new(0),
        settings: settings.clone(),
        language: program.file_name().and_then(|n| n.to_str()).map_or("the language server", |n| Box::leak(n.to_string().into_boxed_str())),
    });
    let heard = server.clone();
    std::thread::spawn(move || {
        heard.listen(stdout);
        let _ = child.wait();
    });
    let folder = json!([{ "uri": uri(root), "name": root.file_name().and_then(|n| n.to_str()).unwrap_or("root") }]);
    let capabilities = json!({
        "textDocument": {
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "definition": { "linkSupport": true },
            "publishDiagnostics": { "relatedInformation": false },
            "synchronization": { "didSave": false },
        },
        "window": { "workDoneProgress": true },
        "workspace": { "workspaceFolders": true, "configuration": true },
        "general": { "positionEncodings": ["utf-16"] },
    });
    let initialize = json!({
        "processId": std::process::id(),
        "rootUri": uri(root),
        "workspaceFolders": folder,
        "capabilities": capabilities,
        "initializationOptions": settings,
        "clientInfo": { "name": "tau" },
    });
    server.ask_within("initialize", initialize, STARTING)?;
    server.notify("initialized", json!({}))?;
    Ok(server)
}

impl Server {
    fn send(&self, message: &Value) -> Result<(), String> {
        let body = message.to_string();
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| stdin.flush()).map_err(|e| format!("the language server is gone: {e}"))
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        self.ask_within(method, params, ASKING)
    }

    fn ask_within(&self, method: &str, params: Value, within: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (send, answer) = channel();
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).insert(id, send);
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let answered = answer.recv_timeout(within);
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        match answered {
            Ok(answer) => answer,
            Err(_) => {
                let _ = self.notify("$/cancelRequest", json!({ "id": id }));
                Err(format!("{method}: no answer in time"))
            }
        }
    }

    /// Where the name `word` is made in the project, by the server: the file, and the line
    /// (from 0) the name's on.
    fn find(&self, word: &str) -> Result<Option<(PathBuf, usize)>, String> {
        let found = match self.ask("workspace/symbol", json!({ "query": word })) {
            Err(why) if why.contains("content modified") => return Ok(None),
            found => found?,
        };
        let symbols = found.as_array().cloned().unwrap_or_default();
        let named = |symbol: &&Value| {
            let name = symbol["name"].as_str().unwrap_or_default();
            name == word || name.strip_suffix("()").is_some_and(|name| name == word) || name.rsplit([':', '.']).next() == Some(word)
        };
        for symbol in symbols.iter().filter(named) {
            let location = &symbol["location"];
            let Some(file) = location["uri"].as_str().and_then(path_of) else { continue };
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            let range = &location["range"];
            let from = range["start"]["line"].as_u64().unwrap_or(0) as usize;
            let to = range["end"]["line"].as_u64().map_or(from, |to| to as usize).max(from);
            if let Some(line) = (from..=to.min(from + NEAR)).find(|&at| lines.get(at).is_some_and(|line| has_word(line, word))) {
                return Ok(Some((file, line)));
            }
        }
        Ok(None)
    }

    /// The server has `path` as it is now.
    fn sync(&self, path: &Path, text: &str) -> Result<(), String> {
        let language = language_of(path).map_or("plaintext", |language| language.id);
        let language = match (language, path.extension().and_then(|e| e.to_str())) {
            ("cpp", Some("c" | "h")) => "c",
            ("cpp", Some("m")) => "objective-c",
            ("typescript", Some("js" | "jsx" | "mjs" | "cjs")) => "javascript",
            ("typescript", Some("tsx")) => "typescriptreact",
            (language, _) => language,
        };
        let mut opened = self.opened.lock().unwrap_or_else(|e| e.into_inner());
        match opened.get_mut(path) {
            Some((_, was)) if was == text => Ok(()),
            Some((version, was)) => {
                *version += 1;
                *was = text.to_string();
                let changed = json!({ "textDocument": { "uri": uri(path), "version": *version }, "contentChanges": [{ "text": text }] });
                self.notify("textDocument/didChange", changed)
            }
            None => {
                opened.insert(path.to_path_buf(), (1, text.to_string()));
                self.notify("textDocument/didOpen", json!({ "textDocument": { "uri": uri(path), "languageId": language, "version": 1, "text": text } }))
            }
        }
    }

    fn listen(&self, stdout: impl Read) {
        let mut reader = BufReader::new(stdout);
        let mut working: HashSet<String> = HashSet::new();
        while let Some(message) = read_message(&mut reader) {
            let id = message.get("id").cloned();
            match (message.get("method").and_then(Value::as_str), id) {
                (Some(method), Some(id)) => {
                    let result = match method {
                        "workspace/configuration" => json!(vec![self.settings.clone(); message["params"]["items"].as_array().map_or(0, Vec::len)]),
                        "workspace/workspaceFolders" => Value::Null,
                        _ => Value::Null,
                    };
                    let _ = self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
                }
                (Some("$/progress"), None) => {
                    let token = message["params"]["token"].to_string();
                    match message["params"]["value"]["kind"].as_str() {
                        Some("begin") => working.insert(token),
                        Some("end") => working.remove(&token),
                        _ => false,
                    };
                    self.working.store(working.len(), Ordering::SeqCst);
                }
                (Some("textDocument/publishDiagnostics"), None) => heard_diagnostics(&message["params"]),
                (Some(_), None) => {}
                (None, Some(id)) => {
                    let Some(id) = id.as_i64() else { continue };
                    let answer = match message.get("error") {
                        Some(error) => Err(error["message"].as_str().unwrap_or("the language server failed").to_string()),
                        None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    if let Some(send) = self.asked.lock().unwrap_or_else(|e| e.into_inner()).remove(&id) {
                        let _ = send.send(answer);
                    }
                }
                (None, None) => {}
            }
        }
        for (_, send) in self.asked.lock().unwrap_or_else(|e| e.into_inner()).drain() {
            let _ = send.send(Err("the language server stopped".into()));
        }
    }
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

fn read_message(reader: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).ok()? == 0 {
            return None;
        }
        let header = header.trim();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    reader.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok().or(Some(Value::Null))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_nearest_the_column_is_asked_about() {
        assert_eq!(nearest("let x = foo(foo_bar, foo);", "foo", 22), 21);
        assert_eq!(nearest("let x = foo(foo_bar, foo);", "foo", 3), 8);
        assert_eq!(nearest("    é.len()", "len", 0), 6);
        assert_eq!(utf16_column("𝓍 = y", 4), 5);
        assert_eq!(nearest("abc", "zzz", 2), 2);
    }

    #[test]
    fn hovers_come_as_markdown_whatever_their_shape() {
        assert_eq!(markdown(&json!({ "kind": "markdown", "value": " ```rust\nfn f()\n``` " })).as_deref(), Some("```rust\nfn f()\n```"));
        assert_eq!(markdown(&json!([{ "language": "c", "value": "int x" }, "an x"])).as_deref(), Some("```c\nint x\n```\n\nan x"));
        assert_eq!(markdown(&Value::Null), None);
        assert_eq!(uri(Path::new("/a b/ç.rs")), "file:///a%20b/%C3%A7.rs");
        assert_eq!(path_of("file:///a%20b/%C3%A7.rs"), Some(PathBuf::from("/a b/ç.rs")));
    }

    #[test]
    fn a_word_moved_since_is_found_on_a_line_near() {
        let lines = ["fn a() {}", "", "fn b() { a() }", "let a_b = 1;"];
        assert_eq!(line_with(&lines, 0, "b"), Some(2));
        assert_eq!(line_with(&lines, 3, "a"), Some(2));
        assert_eq!(line_with(&lines, 9, "zzz"), Some(3));
        assert_eq!(language_named("Rust").map(|l| l.id), Some("rust"));
        assert_eq!(language_named("py").map(|l| l.id), Some("python"));
    }

    #[test]
    #[ignore]
    fn rust_analyzer_says_what_a_function_is() {
        let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/lsp.rs");
        let text = std::fs::read_to_string(&file).unwrap();
        let line = text.lines().position(|line| line.contains("let character = utf16_column")).unwrap() + 1;
        let mut said = None;
        for _ in 0..30 {
            said = hover(&file, line, 24, "utf16_column").unwrap();
            if said.as_deref().is_some_and(|said| said.contains("fn utf16_column")) {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        assert!(said.unwrap().contains("fn utf16_column(line: &str, chars: usize) -> usize"));
        seen(file.to_str().unwrap());
        let mut found = None;
        for _ in 0..30 {
            found = hover_symbol("language_named", Some("rust")).unwrap();
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        assert!(found.unwrap().contains("fn language_named(lang: &str)"));
    }
}

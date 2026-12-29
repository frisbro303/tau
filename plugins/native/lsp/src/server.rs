use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::languages::{Language, found, language_of};
use crate::servers::{ASKING, Heard, NEAR, STARTING, diagnostics, has_word, path_of, uri};
use crate::wire::{self, Answer, Incoming, Outgoing};

pub(crate) struct Server {
    pub(crate) stdin: Mutex<ChildStdin>,
    pub(crate) asked: Mutex<HashMap<i64, Sender<Result<Value, String>>>>,
    pub(crate) next: AtomicI64,
    pub(crate) opened: Mutex<HashMap<PathBuf, (i64, String)>>,
    pub(crate) working: AtomicUsize,
    pub(crate) settings: Value,
    pub(crate) language: &'static str,
    heard: Heard,
}

pub(crate) fn start(language: &'static Language, root: &Path, heard: Heard) -> Result<Arc<Server>, String> {
    let (program, args) = language.servers.iter().find_map(|command| Some((found(command[0])?, &command[1..]))).ok_or_else(|| {
        format!("no language server for {} is installed ({})", language.id, language.servers.iter().map(|c| c[0]).collect::<Vec<_>>().join(", "))
    })?;
    let settings = match language.id {
        "rust" => json!({ "workspace": { "symbol": { "search": { "kind": "all_symbols", "limit": 256 } } } }),
        _ => Value::Null,
    };
    let mut child = Command::new(&program)
        .args(args)
        .current_dir(root)
        .env("PATH", tau_process::login_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", program.display()))?;
    tau_process::reaper::watch(child.id() as i32);
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let server = Arc::new(Server {
        stdin: Mutex::new(child.stdin.take().ok_or("no stdin")?),
        asked: Mutex::new(HashMap::new()),
        next: AtomicI64::new(1),
        opened: Mutex::new(HashMap::new()),
        working: AtomicUsize::new(0),
        settings: settings.clone(),
        language: program.file_name().and_then(|n| n.to_str()).map_or("the language server", |n| Box::leak(n.to_string().into_boxed_str())),
        heard,
    });
    let listening = server.clone();
    std::thread::spawn(move || {
        listening.listen(stdout);
        let _ = child.wait();
    });
    let root_uri = uri(root);
    let folder = wire::Folder { uri: &root_uri, name: root.file_name().and_then(|n| n.to_str()).unwrap_or("root") };
    let capabilities = json!({
        "textDocument": {
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "definition": { "linkSupport": true },
            "completion": {
                "completionItem": { "snippetSupport": false, "documentationFormat": ["plaintext"], "labelDetailsSupport": true },
                "contextSupport": true,
            },
            "publishDiagnostics": { "relatedInformation": false },
            "synchronization": { "didSave": false },
        },
        "window": { "workDoneProgress": true },
        "workspace": { "workspaceFolders": true, "configuration": true },
        "general": { "positionEncodings": ["utf-16"] },
    });
    let initialize = wire::Initialize {
        process_id: std::process::id(),
        root_uri: &root_uri,
        workspace_folders: [folder],
        capabilities,
        initialization_options: &settings,
        client_info: wire::Client { name: "tau" },
    };
    server.ask_within::<Value>("initialize", initialize, STARTING)?;
    server.notify("initialized", wire::Empty {})?;
    Ok(server)
}

impl Server {
    pub(crate) fn send(&self, message: &impl Serialize) -> Result<(), String> {
        let body = serde_json::to_string(message).map_err(|e| e.to_string())?;
        let mut stdin = self.stdin.lock().unwrap_or_else(|e| e.into_inner());
        write!(stdin, "Content-Length: {}\r\n\r\n{body}", body.len()).and_then(|()| stdin.flush()).map_err(|e| format!("the language server is gone: {e}"))
    }

    fn notify(&self, method: &str, params: impl Serialize) -> Result<(), String> {
        self.send(&Outgoing { jsonrpc: "2.0", id: None, method, params })
    }

    /// `method`, asked, and its answer, as `R`.
    pub(crate) fn ask<R: DeserializeOwned>(&self, method: &str, params: impl Serialize) -> Result<R, String> {
        self.ask_within(method, params, ASKING)
    }

    fn ask_within<R: DeserializeOwned>(&self, method: &str, params: impl Serialize, within: Duration) -> Result<R, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (send, answer) = channel();
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).insert(id, send);
        self.send(&Outgoing { jsonrpc: "2.0", id: Some(id), method, params })?;
        let answered = answer.recv_timeout(within);
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        match answered {
            Ok(answer) => serde_json::from_value(answer?).map_err(|e| format!("{method}: the answer isn't one tau reads ({e})")),
            Err(_) => {
                let _ = self.notify("$/cancelRequest", wire::Cancel { id });
                Err(format!("{method}: no answer in time"))
            }
        }
    }

    /// Where the name `word` is made in the project, by the server: the file, and the line
    /// (from 0) the name's on.
    pub(crate) fn find(&self, word: &str) -> Result<Option<(PathBuf, usize)>, String> {
        let found: Option<Vec<wire::Symbol>> = match self.ask("workspace/symbol", wire::Query { query: word }) {
            Err(why) if why.contains("content modified") => return Ok(None),
            found => found?,
        };
        let named = |symbol: &&wire::Symbol| {
            let name = symbol.name.as_str();
            name == word || name.strip_suffix("()").is_some_and(|name| name == word) || name.rsplit([':', '.']).next() == Some(word)
        };
        for symbol in found.unwrap_or_default().iter().filter(named) {
            let Some(file) = path_of(&symbol.location.uri) else { continue };
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let lines: Vec<&str> = text.lines().collect();
            let range = symbol.location.range.unwrap_or_default();
            let (from, to) = (range.start.line, range.end.line.max(range.start.line));
            if let Some(line) = (from..=to.min(from + NEAR)).find(|&at| lines.get(at).is_some_and(|line| has_word(line, word))) {
                return Ok(Some((file, line)));
            }
        }
        Ok(None)
    }

    /// The server has `path` as it is now.
    pub(crate) fn sync(&self, path: &Path, text: &str) -> Result<(), String> {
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
                let changed =
                    wire::DidChange { text_document: wire::Versioned { uri: &uri(path), version: *version }, content_changes: [wire::Whole { text }] };
                self.notify("textDocument/didChange", changed)
            }
            None => {
                opened.insert(path.to_path_buf(), (1, text.to_string()));
                let document = wire::Opened { uri: &uri(path), language_id: language, version: 1, text };
                self.notify("textDocument/didOpen", wire::DidOpen { text_document: document })
            }
        }
    }

    fn listen(&self, stdout: impl Read) {
        let mut reader = BufReader::new(stdout);
        let mut working: HashSet<String> = HashSet::new();
        while let Some(read) = read_message(&mut reader) {
            let Some(message) = read else { continue };
            let Incoming { id, method, params, result, error } = message;
            match (method.as_deref(), id) {
                (Some(method), Some(id)) => {
                    let result = match method {
                        "workspace/configuration" => {
                            let asked = serde_json::from_value::<wire::Configuration>(params).map_or(0, |asked| asked.items.len());
                            json!(vec![self.settings.clone(); asked])
                        }
                        _ => Value::Null,
                    };
                    let _ = self.send(&Answer { jsonrpc: "2.0", id, result });
                }
                (Some("$/progress"), None) => {
                    let Ok(progress) = serde_json::from_value::<wire::Progress>(params) else { continue };
                    let token = progress.token.to_string();
                    match progress.value.kind.as_deref() {
                        Some("begin") => working.insert(token),
                        Some("end") => working.remove(&token),
                        _ => false,
                    };
                    self.working.store(working.len(), Ordering::SeqCst);
                }
                (Some("textDocument/publishDiagnostics"), None) => {
                    let Ok(published) = serde_json::from_value::<wire::Published>(params) else { continue };
                    if let Some((path, found)) = diagnostics(published) {
                        let text = self.opened.lock().unwrap_or_else(|e| e.into_inner()).get(&path).map(|(_, text)| text.clone()).unwrap_or_default();
                        (self.heard)(path, found, text);
                    }
                }
                (Some(_), None) => {}
                (None, Some(id)) => {
                    let Some(id) = id.as_i64() else { continue };
                    let answer = match error {
                        Some(error) if error.message.is_empty() => Err("the language server failed".to_string()),
                        Some(error) => Err(error.message),
                        None => Ok(result),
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

/// The next message: none once the server's gone; `Some(None)` for one that isn't JSON-RPC.
fn read_message(reader: &mut impl BufRead) -> Option<Option<Incoming>> {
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
    Some(serde_json::from_slice(&body).ok())
}

//! `lsp`, a plugin built into tau: language servers, for code tau shows and edits. rust-analyzer
//! for Rust, clangd for C, and so on, whichever are installed. For plugins only: an editor
//! sends its text as it's typed (`edit`), and asks what's wrong in it (`problems`), what could
//! be typed (`complete`) and where something's made (`definition`); what a word the mouse rests
//! on is, in a file or in code shown (`hover`, `peek`), comes as Typst.
//!
//! - [`servers`]: the servers, one per language and project
//! - [`places`]: places in a text, as servers count them and as tau does
//! - [`typst`]: what a server says, as Typst

mod languages;
pub mod places;
mod server;
pub mod servers;
#[cfg(test)]
mod tests;
pub mod typst;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tau_protocol::{Cmd, Command, Flags, Manifest, Msg, View};
use tau_sdk::tasks::answer_blocking;
use tau_sdk::{App, command};

/// The link round a line of a file's code: `tau-code:<line>:<path>`.
pub const ANCHOR: &str = "tau-code:";
/// The link round code with no file: `tau-word:<lang>`.
pub const WORD: &str = "tau-word:";

pub struct Lsp {
    servers: servers::Servers,
    problems: Arc<Problems>,
    /// The files each caller has open, as it's sent them: a hover reads one as it was sent.
    editing: HashMap<u64, HashSet<PathBuf>>,
    /// Each file's latest edit, by its number: one sent at a time, and one older than another
    /// waiting, not at all.
    edits: Arc<Mutex<HashMap<PathBuf, u64>>>,
    sending: Arc<Mutex<()>>,
    edited: u64,
}

/// What the servers found wrong, by file, each with how many times it's changed and the text
/// it was found in; and, told when that changes, the calls waiting for it.
#[derive(Default)]
struct Problems {
    found: Mutex<HashMap<PathBuf, Found>>,
    changed: Condvar,
}

struct Found {
    changed: u64,
    problems: Vec<servers::Diagnostic>,
    text: String,
}

impl Problems {
    /// A server said what's wrong in `path`, in `text`: those waiting for it are told.
    fn heard(&self, path: PathBuf, problems: Vec<servers::Diagnostic>, text: String) {
        let mut found = self.found.lock().unwrap_or_else(|e| e.into_inner());
        let changed = found.get(&path).map_or(1, |found| found.changed + 1);
        found.insert(path, Found { changed, problems, text });
        self.changed.notify_all();
    }

    /// What's wrong in `path` once it's changed more than `after` times: none if it's stopped first.
    fn after(&self, path: &Path, after: u64, stop: &AtomicBool) -> Option<Value> {
        let mut found = self.found.lock().unwrap_or_else(|e| e.into_inner());
        while !stop.load(Ordering::SeqCst) {
            if let Some(now) = found.get(path).filter(|now| now.changed > after) {
                return Some(said(now));
            }
            found = self.changed.wait_timeout(found, Duration::from_millis(250)).unwrap_or_else(|e| e.into_inner()).0;
        }
        None
    }
}

/// What's wrong in a file, as `problems` answers: byte offsets into the text it was found in.
fn said(found: &Found) -> Value {
    let problems: Vec<Value> = found
        .problems
        .iter()
        .map(|problem| {
            let (from, to) = places::range(&found.text, problem.from, problem.to);
            json!({ "from": from, "to": to, "error": problem.error, "message": problem.message })
        })
        .collect();
    json!({ "changed": found.changed, "problems": problems })
}

fn hidden(name: &str, description: &str, input: Value) -> Command {
    Command { hidden: true, ..command(name, description, input) }
}

impl App for Lsp {
    fn manifest() -> Manifest {
        let path = json!({ "type": "string" });
        let provides = vec![
            hidden(
                "edit",
                "A file as it is in an editor, to its language server: an error if it has none.",
                json!({ "type": "object", "properties": { "path": path, "text": { "type": "string" } }, "required": ["path", "text"] }),
            ),
            hidden("close", "A file no longer in the caller's editor.", json!({ "type": "object", "properties": { "path": path }, "required": ["path"] })),
            hidden(
                "problems",
                "What's wrong in a file, once it's changed `after` times: `changed`, and the problems (byte offsets `from` and `to`, \
                 `error`, `message`).",
                json!({ "type": "object", "properties": { "path": path, "after": { "type": "integer" } }, "required": ["path"] }),
            ),
            hidden(
                "complete",
                "What could be typed at byte `at` of a file whose text is `text`: `label`, `insert`, `from` (where what's put in starts, \
                 if the server says), `detail`, `filter`.",
                json!({ "type": "object", "properties": { "path": path, "text": { "type": "string" }, "at": { "type": "integer" } }, "required": ["path", "text", "at"] }),
            ),
            hidden(
                "definition",
                "Where what's at byte `at` of a file whose text is `text` is made: `path`, `line` (from 0) and `character` (UTF-16 \
                 units), or null.",
                json!({ "type": "object", "properties": { "path": path, "text": { "type": "string" }, "at": { "type": "integer" } }, "required": ["path", "text", "at"] }),
            ),
            hidden(
                "hover",
                "What `word`, near `column` (characters, from 0) on `line` (from 1) of a file, is: Typst, or null.",
                json!({ "type": "object", "properties": {
                    "path": path, "line": { "type": "integer" }, "column": { "type": "integer" }, "word": { "type": "string" }
                }, "required": ["path", "line", "word"] }),
            ),
            hidden(
                "peek",
                "What `word` in a link round code is (`tau-code:<line>:<path>`, or `tau-word:<lang>` for code with no file, looked for \
                 in the projects of the files `near`): Typst, or null.",
                json!({ "type": "object", "properties": {
                    "url": { "type": "string" }, "word": { "type": "string" }, "column": { "type": "integer" },
                    "near": { "type": "array", "items": { "type": "string" } }
                }, "required": ["url", "word"] }),
            ),
        ];
        Manifest { about: "language servers: what's wrong in code, what could be typed, and what a word is".into(), provides, ..tau_sdk::manifest("lsp") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Lsp::new(), vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, caller } => self.used(call, &command, &input, caller).map(|said| tau_sdk::done(call, said)).into_iter().collect(),
            Msg::Left(caller) => {
                self.editing.remove(&caller);
                vec![]
            }
            _ => vec![],
        }
    }

    fn view(&self) -> View {
        View::default()
    }
}

fn path(input: &Value) -> Result<PathBuf, String> {
    input["path"].as_str().filter(|path| !path.is_empty()).map(|path| languages::resolve(Path::new(path))).ok_or("missing `path`".into())
}

fn text(input: &Value) -> Result<String, String> {
    input["text"].as_str().map(str::to_string).ok_or("missing `text`".into())
}

fn at(input: &Value) -> usize {
    input["at"].as_u64().unwrap_or(0) as usize
}

fn typst(said: Result<Option<String>, String>) -> Result<Value, String> {
    said.map(|said| said.map_or(Value::Null, |markdown| json!(typst::typst(&markdown))))
}

impl Lsp {
    fn new() -> Self {
        let problems = Arc::new(Problems::default());
        let told = problems.clone();
        let servers = servers::Servers::new(move |path, found, text| told.heard(path, found, text));
        Lsp { servers, problems, editing: HashMap::new(), edits: Arc::default(), sending: Arc::default(), edited: 0 }
    }

    /// A use of `command`: what it says now, or none if it's answered later.
    fn used(&mut self, call: u64, command: &str, input: &Value, caller: u64) -> Option<Result<Value, String>> {
        let path = match path(input) {
            Ok(path) => path,
            Err(_) if command == "peek" => PathBuf::new(),
            Err(why) => return Some(Err(why)),
        };
        Some(match command {
            "edit" => {
                let text = match text(input) {
                    Ok(text) => text,
                    Err(why) => return Some(Err(why)),
                };
                if !servers::has_server(&path) {
                    return Some(Err("no language server for this kind of file".into()));
                }
                self.editing.entry(caller).or_default().insert(path.clone());
                self.edit(call, path, text);
                return None;
            }
            "close" => {
                if let Some(editing) = self.editing.get_mut(&caller) {
                    editing.remove(&path);
                }
                Ok(Value::Null)
            }
            "problems" => {
                let after = input["after"].as_u64().unwrap_or(0);
                let problems = self.problems.clone();
                answer_blocking(call, move |stop| problems.after(&path, after, stop).ok_or("stopped".into()));
                return None;
            }
            "complete" => {
                let (text, at) = match text(input) {
                    Ok(text) => (text, at(input)),
                    Err(why) => return Some(Err(why)),
                };
                let servers = self.servers.clone();
                answer_blocking(call, move |_| {
                    let (line, _, character) = places::place(&text, at);
                    let found = servers.complete(&path, &text, line, character)?;
                    let found: Vec<Value> = found
                        .into_iter()
                        .map(|item| {
                            let from = item.from.map(|(line, character)| places::offset(&text, line, character));
                            json!({ "label": item.label, "insert": item.insert, "from": from, "detail": item.detail, "filter": item.filter })
                        })
                        .collect();
                    Ok(json!(found))
                });
                return None;
            }
            "definition" => {
                let (text, at) = match text(input) {
                    Ok(text) => (text, at(input)),
                    Err(why) => return Some(Err(why)),
                };
                let servers = self.servers.clone();
                answer_blocking(call, move |_| {
                    servers.edit(&path, &text)?;
                    let (line, _, character) = places::place(&text, at);
                    let found = servers.definition(&path, line, character)?;
                    Ok(found.map_or(Value::Null, |(path, line, character)| json!({ "path": path, "line": line, "character": character })))
                });
                return None;
            }
            "hover" => {
                let editing = self.editing.values().any(|editing| editing.contains(&path));
                let (line, column) = (input["line"].as_u64().unwrap_or(1) as usize, input["column"].as_u64().unwrap_or(0) as usize);
                let word = input["word"].as_str().unwrap_or_default().to_string();
                let servers = self.servers.clone();
                answer_blocking(call, move |_| typst(servers.hover(&path, line, column, &word, editing)));
                return None;
            }
            "peek" => {
                let url = input["url"].as_str().unwrap_or_default().to_string();
                let word = input["word"].as_str().unwrap_or_default().to_string();
                let column = input["column"].as_u64().unwrap_or(0) as usize;
                let near: Vec<PathBuf> = input["near"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
                let editing: HashSet<PathBuf> = self.editing.values().flatten().cloned().collect();
                let servers = self.servers.clone();
                answer_blocking(call, move |_| typst(peek(&servers, &url, &word, column, &near, &editing)));
                return None;
            }
            other => Err(format!("there's no command `lsp.{other}`")),
        })
    }

    /// `text`, `path` as it is now, to its server, in turn: unless a newer edit of it's come first.
    fn edit(&mut self, call: u64, path: PathBuf, text: String) {
        self.edited += 1;
        let this = self.edited;
        self.edits.lock().unwrap_or_else(|e| e.into_inner()).insert(path.clone(), this);
        let (servers, edits, sending) = (self.servers.clone(), self.edits.clone(), self.sending.clone());
        answer_blocking(call, move |_| {
            let _turn = sending.lock().unwrap_or_else(|e| e.into_inner());
            if edits.lock().unwrap_or_else(|e| e.into_inner()).get(&path) != Some(&this) {
                return Ok(Value::Null);
            }
            servers.edit(&path, &text).map(|()| Value::Null)
        });
    }
}

/// What `word` in a link round code is.
fn peek(servers: &servers::Servers, url: &str, word: &str, column: usize, near: &[PathBuf], editing: &HashSet<PathBuf>) -> Result<Option<String>, String> {
    if let Some(lang) = url.strip_prefix(WORD) {
        return servers.hover_symbol(word, Some(lang), near);
    }
    let Some((line, path)) = url.strip_prefix(ANCHOR).and_then(|rest| rest.split_once(':')) else { return Ok(None) };
    let line = line.parse().map_err(|_| "no line in the link")?;
    let path = languages::resolve(Path::new(path));
    servers.hover(&path, line, column, word, editing.contains(&path))
}

#[cfg(test)]
mod app {
    use tau_sdk::outbox::Outbox;

    use super::*;

    fn used(lsp: &mut Lsp, call: u64, command: &str, input: Value) -> Vec<Cmd> {
        lsp.update(Msg::Used { call, command: command.into(), input, caller: 1 }, 0)
    }

    fn running() -> (tau_sdk::Runtime<Lsp>, std::sync::mpsc::Receiver<Vec<Cmd>>, Outbox) {
        use tau_protocol::Plugin;
        let (send, sent) = std::sync::mpsc::channel();
        let outbox = Outbox::new(move |cmds| drop(send.send(cmds)));
        let mut lsp = tau_sdk::Runtime::<Lsp>::default();
        tau_sdk::outbox::with(&outbox, || lsp.init(Flags::default(), 0));
        (lsp, sent, outbox)
    }

    #[test]
    fn its_commands_are_for_plugins_and_not_agents() {
        assert!(Lsp::manifest().provides.iter().all(|command| command.hidden));
    }

    #[test]
    fn a_file_with_no_server_is_refused() {
        let (mut lsp, _) = Lsp::init(Flags::default());
        let said = used(&mut lsp, 1, "edit", json!({ "path": "/d/notes.txt", "text": "hi" }));
        assert!(matches!(&said[..], [Cmd::Reply { call: 1, part: tau_protocol::Part::Done(Err(_)) }]), "{said:?}");
    }

    #[test]
    fn what_is_wrong_is_waited_for_and_told_once_a_server_says() {
        use tau_protocol::{Part, Plugin};
        let (mut lsp, sent, outbox) = running();
        let path = PathBuf::from("/d/waits.rs");
        let asked = |lsp: &mut tau_sdk::Runtime<Lsp>, call| {
            let input = json!({ "path": path, "after": 0 });
            tau_sdk::outbox::with(&outbox, || lsp.update(Msg::Used { call, command: "problems".into(), input, caller: 1 }, 0).cmds)
        };
        assert!(asked(&mut lsp, 2).is_empty(), "it waits");
        let found = servers::Diagnostic { from: (0, 4), to: (0, 5), error: true, message: "no".into() };
        lsp.app().unwrap().problems.heard(path.clone(), vec![found], "let x;".into());
        let woken = sent.recv_timeout(Duration::from_secs(5)).unwrap();
        let [Cmd::Wake { tag, .. }] = &woken[..] else { panic!("{woken:?}") };
        let told = tau_sdk::outbox::with(&outbox, || lsp.update(Msg::Woke(tag.clone()), 0).cmds);
        let [Cmd::Reply { call: 2, part: Part::Done(Ok(said)) }] = &told[..] else { panic!("{told:?}") };
        assert_eq!((said["changed"].clone(), said["problems"][0]["message"].clone()), (json!(1), json!("no")));
        assert_eq!((said["problems"][0]["from"].clone(), said["problems"][0]["to"].clone()), (json!(4), json!(5)));
    }

    #[test]
    fn a_link_round_code_says_where_it_is() {
        let servers = Lsp::new().servers;
        assert_eq!(peek(&servers, "https://x", "w", 0, &[], &HashSet::new()), Ok(None));
        assert!(peek(&servers, "tau-code:x:/a.rs", "w", 0, &[], &HashSet::new()).is_err());
    }
}

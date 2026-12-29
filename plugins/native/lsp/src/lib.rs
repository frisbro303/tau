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
use tau_protocol::calls::{Call, lsp};
use tau_protocol::{Error, ErrorKind};
use tau_protocol::{Cmd, Command, Flags, Manifest, Msg, View};
use tau_sdk::tasks::{answer_blocking, answer_call_blocking};
use tau_sdk::{App, command};

/// The link round a line of a file's code: `tau-code:<line>:<path>`.
pub const ANCHOR: &str = "tau-code:";
/// The link round code with no file: `tau-word:<lang>`.
pub const WORD: &str = "tau-word:";

pub struct Lsp {
    servers: servers::Servers,
    problems: Arc<Problems>,
    /// The files each caller has open, as it's sent them, each with its version: a hover reads
    /// one as it was sent.
    editing: HashMap<u64, HashMap<PathBuf, (u64, String)>>,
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
    fn after(&self, path: &Path, after: u64, stop: &AtomicBool) -> Option<lsp::Found> {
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
fn said(found: &Found) -> lsp::Found {
    let problem = |problem: &servers::Diagnostic| {
        let (from, to) = places::range(&found.text, problem.from, problem.to);
        lsp::Problem { from, to, error: problem.error, message: problem.message.clone() }
    };
    lsp::Found { changed: found.changed, problems: found.problems.iter().map(problem).collect() }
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
            Msg::Used { call, command, input, caller } => self.used(call, &command, input, caller).map(|said| tau_sdk::done(call, said)).into_iter().collect(),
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

/// `text` with `changes` made, each to what the last made: none if one isn't in it.
fn changed(text: &str, changes: &[lsp::Change]) -> Option<String> {
    let mut text = text.to_string();
    for change in changes {
        let fits = change.from <= change.to && change.to <= text.len() && text.is_char_boundary(change.from) && text.is_char_boundary(change.to);
        if !fits {
            return None;
        }
        text.replace_range(change.from..change.to, &change.text);
    }
    Some(text)
}

/// The caller's copy of a file isn't what it thinks: it's to send all of it again.
fn out_of_step() -> Error {
    Error::new(ErrorKind::OutOfStep, "out of step: send the whole text")
}

fn path(path: &str) -> PathBuf {
    languages::resolve(Path::new(path))
}

fn typst(said: Result<Option<servers::Hovered>, String>) -> Result<Option<lsp::Hovered>, Error> {
    Ok(said?.map(|said| lsp::Hovered { typst: typst::typst(&said.markdown), settled: said.settled }))
}

impl Lsp {
    fn new() -> Self {
        let problems = Arc::new(Problems::default());
        let told = problems.clone();
        let servers = servers::Servers::new(move |path, found, text| told.heard(path, found, text));
        Lsp { servers, problems, editing: HashMap::new(), edits: Arc::default(), sending: Arc::default(), edited: 0 }
    }

    /// A use of `command`, answered now or later.
    fn used(&mut self, call: u64, command: &str, input: Value, caller: u64) -> Option<Result<Value, Error>> {
        let servers = self.servers.clone();
        match command {
            "edit" => {
                let edit = match lsp::Edit::read(input) {
                    Ok(edit) => edit,
                    Err(why) => return Some(Err(why)),
                };
                let path = path(&edit.path);
                if !servers::has_server(&path) {
                    return Some(Err(Error::new(ErrorKind::Unavailable, "no language server for this kind of file")));
                }
                let copies = self.editing.entry(caller).or_default();
                let text = match (edit.text, copies.get_mut(&path)) {
                    (Some(text), _) => text,
                    (None, Some((version, text))) if *version == edit.base => match changed(text, &edit.changes) {
                        Some(now) => now,
                        None => return Some(Err(out_of_step())),
                    },
                    (None, _) => return Some(Err(out_of_step())),
                };
                copies.insert(path.clone(), (edit.version, text.clone()));
                self.edit(call, path, text);
            }
            "close" => {
                let close = lsp::Close::read(input).map(|close| path(&close.path));
                if let (Ok(path), Some(editing)) = (&close, self.editing.get_mut(&caller)) {
                    editing.remove(path);
                }
                return Some(close.map(|_| Value::Null));
            }
            "problems" => {
                let problems = self.problems.clone();
                answer_call_blocking(call, input, move |asked: lsp::Problems, stop| {
                    problems.after(&path(&asked.path), asked.after, stop).ok_or_else(Error::stopped)
                });
            }
            "complete" => answer_call_blocking(call, input, move |asked: lsp::Complete, _| {
                let (line, _, character) = places::place(&asked.text, asked.at);
                let found = servers.complete(&path(&asked.path), &asked.text, line, character)?;
                let completion = |item: servers::Completion| lsp::Completion {
                    from: item.from.map(|(line, character)| places::offset(&asked.text, line, character)),
                    label: item.label,
                    insert: item.insert,
                    detail: item.detail,
                    filter: item.filter,
                };
                Ok(found.into_iter().map(completion).collect())
            }),
            "definition" => answer_call_blocking(call, input, move |asked: lsp::Definition, _| {
                let file = path(&asked.path);
                servers.edit(&file, &asked.text)?;
                let (line, _, character) = places::place(&asked.text, asked.at);
                let found = servers.definition(&file, line, character)?;
                Ok(found.map(|(path, line, character)| lsp::Place { path: path.to_string_lossy().into_owned(), line, character }))
            }),
            "hover" => {
                let editing: HashSet<PathBuf> = self.editing.values().flat_map(HashMap::keys).cloned().collect();
                answer_call_blocking(call, input, move |asked: lsp::Hover, _| {
                    let file = path(&asked.path);
                    typst(servers.hover(&file, asked.line, asked.column, &asked.word, editing.contains(&file)))
                });
            }
            "peek" => {
                let editing: HashSet<PathBuf> = self.editing.values().flat_map(HashMap::keys).cloned().collect();
                answer_call_blocking(call, input, move |asked: lsp::Peek, _| {
                    let near: Vec<PathBuf> = asked.near.iter().map(PathBuf::from).collect();
                    typst(peek(&servers, &asked.url, &asked.word, asked.column, &near, &editing))
                });
            }
            other => return Some(Err(Error::no_command("lsp", other))),
        }
        None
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
            servers.edit(&path, &text)?;
            Ok(Value::Null)
        });
    }
}

/// What `word` in a link round code is.
fn peek(
    servers: &servers::Servers,
    url: &str,
    word: &str,
    column: usize,
    near: &[PathBuf],
    editing: &HashSet<PathBuf>,
) -> Result<Option<servers::Hovered>, String> {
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
    fn an_edit_is_what_changed_since_the_version_it_had_or_out_of_step() {
        use tau_protocol::{Part, Plugin};
        let (mut lsp, _, outbox) = running();
        let edit = |lsp: &mut tau_sdk::Runtime<Lsp>, call, input: Value| {
            tau_sdk::outbox::with(&outbox, || lsp.update(Msg::Used { call, command: "edit".into(), input, caller: 1 }, 0).cmds)
        };
        edit(&mut lsp, 1, json!({ "path": "/d/a.rs", "version": 1, "text": "ab" }));
        edit(&mut lsp, 2, json!({ "path": "/d/a.rs", "version": 2, "base": 1, "changes": [{ "from": 2, "to": 2, "text": "c" }] }));
        let copy = lsp.app().unwrap().editing[&1].get(Path::new("/d/a.rs")).cloned();
        assert_eq!(copy, Some((2, "abc".to_string())));
        let stale = edit(&mut lsp, 3, json!({ "path": "/d/a.rs", "version": 9, "base": 5, "changes": [] }));
        assert!(matches!(&stale[..], [Cmd::Reply { call: 3, part: Part::Done(Err(why)) }] if why.kind == ErrorKind::OutOfStep), "{stale:?}");
    }

    #[test]
    fn a_link_round_code_says_where_it_is() {
        let servers = Lsp::new().servers;
        assert_eq!(peek(&servers, "https://x", "w", 0, &[], &HashSet::new()), Ok(None));
        assert!(peek(&servers, "tau-code:x:/a.rs", "w", 0, &[], &HashSet::new()).is_err());
    }
}

use tau_protocol::calls::lsp;
use tau_protocol::{Cmd, Color, ErrorKind, Look, Mark, MarkStyle};
use tau_sdk::tasks::{self, Task, call, files, sleep};

use crate::Editor;

pub const SAVE_AFTER: u64 = 500;
pub const LOOK_EVERY: u64 = 1000;
/// How long typing pauses before its language server's sent the text.
pub const SEND_AFTER: u64 = 250;

/// A file open in the editor: its text as typed, how it stands with the disk, and what its
/// language server finds wrong in it. What it's doing goes with it.
#[derive(Default)]
pub struct Buffer {
    pub key: u64,
    pub path: String,
    pub text: String,
    pub on_disk: Option<String>,
    pub writing: Option<String>,
    pub loading: bool,
    pub selected: (usize, usize),
    pub version: u64,
    pub failed: Option<String>,
    pub at: Option<(usize, usize)>,
    /// It has a language server: none yet known, then whether it has.
    pub served: Option<bool>,
    /// The version its server has, and what's changed since, to send it: with none, the whole
    /// text's sent.
    synced: Option<u64>,
    unsent: Vec<lsp::Change>,
    pub problems: Vec<Problem>,
    reading: Option<Task>,
    looking: Option<Task>,
    saving: Option<Task>,
    writes: Option<Task>,
    sending: Option<Task>,
    watching: Option<Task>,
}

/// What's wrong in a buffer, as its server says: `from..to` of its text.
pub type Problem = lsp::Problem;

/// What a task comes to, done with the editor's buffer `key`, if it still has it.
fn then<T: Send + 'static>(
    key: u64,
    done: impl FnOnce(&mut Buffer, T, &mut Vec<Cmd>) + Send + 'static,
) -> impl FnOnce(&mut Editor, T) -> Vec<Cmd> + Send + 'static {
    tasks::then(move |editor: &mut Editor, said: T, out: &mut Vec<Cmd>| {
        if let Some(buffer) = editor.by_key(key) {
            done(buffer, said, out);
        }
    })
}

impl Buffer {
    pub fn new(key: u64, path: String, at: Option<(usize, usize)>) -> Buffer {
        let mut buffer = Buffer { key, path, loading: true, at, ..Buffer::default() };
        buffer.read();
        buffer
    }

    pub fn field(&self) -> String {
        format!("text:{}", self.key)
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    /// It's read from disk: what's there comes in.
    pub fn read(&mut self) {
        let (path, key) = (self.path.clone(), self.key);
        let work = async move { files::read(&path).await };
        self.reading = Some(tasks::spawn(work, tasks::then(move |editor: &mut Editor, text, out: &mut Vec<Cmd>| editor.came(key, text, out))));
    }

    /// What's on disk, read: whether the cursor's been put where it was asked to be.
    pub fn came(&mut self, text: Result<String, tau_protocol::Error>, out: &mut Vec<Cmd>) -> bool {
        let first = std::mem::take(&mut self.loading);
        if first {
            self.look_soon();
        }
        match text {
            Ok(text) if first => {
                (self.text, self.on_disk, self.synced) = (text.clone(), Some(text.clone()), None);
                out.push(Cmd::SetField { id: self.field(), text });
                let placed = self.go_to_place(out);
                self.changed();
                return placed;
            }
            Ok(theirs) if self.on_disk.as_ref() != Some(&theirs) && self.writing.is_none() => {
                let base = self.on_disk.clone().unwrap_or_default();
                let now = merged(&base, &self.text, &theirs).unwrap_or_else(|| {
                    self.failed = Some("It changed on disk where you were writing: it's as it is there now".into());
                    theirs.clone()
                });
                let (from, to, text) = difference(&self.text, &now);
                let text = text.to_string();
                self.on_disk = Some(theirs);
                out.push(Cmd::Edit { id: self.field(), from, to, text: text.clone() });
                self.applied(from, to, &text);
                self.changed();
            }
            Ok(_) => {}
            Err(why) if first && why.kind == ErrorKind::NotFound => {
                (self.text, self.synced) = (String::new(), None);
                out.push(Cmd::SetField { id: self.field(), text: String::new() });
                self.write();
                self.changed();
            }
            Err(why) if first => self.failed = Some(format!("Couldn't open it: {why}")),
            Err(_) => {}
        }
        false
    }

    /// It's looked at on disk again, in a while, and so on: what changed there comes in.
    fn look_soon(&mut self) {
        let look = |buffer: &mut Buffer, (), _: &mut Vec<Cmd>| {
            buffer.look_soon();
            if buffer.writing.is_none() {
                buffer.read();
            }
        };
        self.looking = Some(tasks::spawn(sleep(LOOK_EVERY), then(self.key, look)));
    }

    pub fn typed(&mut self, from: usize, to: usize, text: &str) {
        if !(from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        self.applied(from, to, text);
        self.changed();
    }

    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        if self.served != Some(false) {
            self.unsent.push(lsp::Change { from, to, text: text.to_string() });
        }
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, text.len()), moved(b, from, to, text.len()));
        for problem in &mut self.problems {
            (problem.from, problem.to) = (moved(problem.from, from, to, text.len()), moved(problem.to, from, to, text.len()));
        }
    }

    /// Its text changed: saved once typing pauses, and sent its server.
    fn changed(&mut self) {
        self.version += 1;
        if self.edited() {
            let save = |buffer: &mut Buffer, (), _: &mut Vec<Cmd>| {
                if buffer.edited() {
                    buffer.write();
                }
            };
            self.saving = Some(tasks::spawn(sleep(SAVE_AFTER), then(self.key, save)));
        }
        if self.served != Some(false) {
            let after = if self.served.is_none() { 0 } else { SEND_AFTER };
            self.sending = Some(tasks::spawn(sleep(after), then(self.key, |buffer: &mut Buffer, (), _| buffer.send())));
        }
    }

    /// Its server sent what's changed since it last was, or, if it's not in step, the whole text.
    fn send(&mut self) {
        let unsent = std::mem::take(&mut self.unsent);
        let (text, base, changes) = match self.synced {
            Some(base) => (None, base, unsent),
            None => (Some(self.text.clone()), 0, vec![]),
        };
        self.synced = Some(self.version);
        let edit = lsp::Edit { path: self.path.clone(), version: self.version, text, base, changes };
        tasks::spawn(call(edit), then(self.key, |buffer: &mut Buffer, said, _| buffer.sent(said))).detach();
    }

    /// Its server has its text: what it finds wrong is watched for, from the first time. If
    /// it's out of step, it's sent the whole text.
    fn sent(&mut self, said: Result<(), tau_protocol::Error>) {
        match said {
            Ok(()) if self.served.is_none() => {
                self.served = Some(true);
                self.watch(0);
            }
            Ok(()) => {}
            Err(why) if why.kind == tau_protocol::ErrorKind::OutOfStep => {
                self.synced = None;
                self.send();
            }
            Err(_) => self.served = Some(false),
        }
    }

    /// What its server finds wrong, once it's changed `after` times.
    fn watch(&mut self, after: u64) {
        let work = call(lsp::Problems { path: self.path.clone(), after });
        let heard = |buffer: &mut Buffer, said: Result<lsp::Found, tau_protocol::Error>, _: &mut Vec<Cmd>| {
            let Ok(found) = said else { return };
            buffer.problems = found.problems;
            buffer.watch(found.changed);
        };
        self.watching = Some(tasks::spawn(work, then(self.key, heard)));
    }

    /// Its problems, marked: each underlined, and said while the cursor's in it.
    pub fn marks(&self) -> impl Iterator<Item = Mark> + '_ {
        self.problems.iter().filter(|problem| problem.to <= self.text.len()).map(|problem| {
            let underline = if problem.error { Color::Danger } else { Color::Warning };
            let style = MarkStyle { underline: Some(underline), wavy: true, ..MarkStyle::default() };
            Mark { from: problem.from, to: problem.to, look: Look::Note { text: problem.message.clone(), style } }
        })
    }

    pub fn write(&mut self) {
        self.writing = Some(self.text.clone());
        let (path, text) = (self.path.clone(), self.text.clone());
        let work = async move { files::write(&path, &text).await };
        self.writes = Some(tasks::spawn(work, then(self.key, |buffer: &mut Buffer, done, _| buffer.wrote(done))));
    }

    fn wrote(&mut self, done: Result<(), tau_protocol::Error>) {
        match done {
            Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
            Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
        }
    }

    /// It's closed: what's typed is saved, and its server's told.
    pub fn close(mut self) {
        if self.edited() {
            self.write();
        }
        if let Some(writes) = self.writes.take() {
            writes.detach();
        }
        if self.served == Some(true) {
            tasks::spawn(call(lsp::Close { path: self.path.clone() }), |_: &mut Editor, _| vec![]).detach();
        }
    }

    pub fn edited(&self) -> bool {
        !self.loading && self.on_disk.as_deref() != Some(self.text.as_str())
    }

    /// The cursor put where it was asked to be, once the text's in: whether it was asked.
    pub fn go_to_place(&mut self, out: &mut Vec<Cmd>) -> bool {
        let Some((line, character)) = self.at.take() else { return false };
        let at = offset(&self.text, line, character);
        self.selected = (at, at);
        out.push(Cmd::Select { id: self.field(), from: at, to: at });
        true
    }

    /// The cursor's line and column, from 1.
    pub fn place(&self) -> (usize, usize) {
        let (line, column) = place(&self.text, self.selected.1);
        (line + 1, column + 1)
    }
}

/// Where `line` (from 0) and `character` (UTF-16 units along it) are in `text`.
pub fn offset(text: &str, line: usize, character: usize) -> usize {
    let start = text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(text.len());
    let row = text[start..].split('\n').next().unwrap_or_default();
    let mut units = 0;
    let within = row.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > character
    });
    start + within.map_or(row.len(), |(ix, _)| ix)
}

/// `at`'s line and how many characters along it, from 0.
pub fn place(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(at.min(text.len()))];
    (before.matches('\n').count(), before.rsplit('\n').next().unwrap_or_default().chars().count())
}

fn moved(at: usize, from: usize, to: usize, len: usize) -> usize {
    if at <= from {
        at
    } else if at >= to {
        at + len - (to - from)
    } else {
        from + len
    }
}

pub fn difference<'a>(was: &str, now: &'a str) -> (usize, usize, &'a str) {
    let mut start = was.bytes().zip(now.bytes()).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(start) || !now.is_char_boundary(start) {
        start -= 1;
    }
    let most = was.len().min(now.len()) - start;
    let mut end = was.bytes().rev().zip(now.bytes().rev()).take(most).take_while(|(a, b)| a == b).count();
    while !was.is_char_boundary(was.len() - end) || !now.is_char_boundary(now.len() - end) {
        end -= 1;
    }
    (start, was.len() - end, &now[start..now.len() - end])
}

pub fn merged(base: &str, ours: &str, theirs: &str) -> Option<String> {
    if ours == base {
        return Some(theirs.to_string());
    }
    let (a, b, mine) = difference(base, ours);
    let (c, d, their) = difference(base, theirs);
    if b <= c && !(a == b && b == c && !mine.is_empty() && !their.is_empty()) {
        Some(format!("{}{mine}{}{their}{}", &base[..a], &base[b..c], &base[d..]))
    } else if d <= a {
        Some(format!("{}{their}{}{mine}{}", &base[..c], &base[d..a], &base[b..]))
    } else {
        None
    }
}

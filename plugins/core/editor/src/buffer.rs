use tau_protocol::Cmd;

pub const SAVE_AFTER: u64 = 500;
pub const LOOK_EVERY: u64 = 1000;

/// A file open in the editor: its text as typed, and how it stands with the disk.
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
    pub looking: bool,
    pub at: Option<(usize, usize)>,
}

impl Buffer {
    pub fn new(key: u64, path: String, at: Option<(usize, usize)>, out: &mut Vec<Cmd>) -> Buffer {
        out.push(Cmd::Read(path.clone()));
        Buffer { key, path, loading: true, at, ..Buffer::default() }
    }

    pub fn field(&self) -> String {
        format!("text:{}", self.key)
    }

    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub fn read(&mut self, text: Result<String, String>, focused: bool, out: &mut Vec<Cmd>) {
        let first = std::mem::take(&mut self.loading);
        if first || std::mem::take(&mut self.looking) {
            out.push(Cmd::Wake { after: LOOK_EVERY, tag: format!("look:{}", self.key) });
        }
        match text {
            Ok(text) if first => {
                (self.text, self.on_disk) = (text.clone(), Some(text.clone()));
                out.push(Cmd::SetField { id: self.field(), text });
                self.go_to_place(focused, out);
                self.changed(out);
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
                self.changed(out);
            }
            Ok(_) => {}
            Err(why) if first && why.contains("os error 2") => {
                self.text.clear();
                out.push(Cmd::SetField { id: self.field(), text: String::new() });
                self.write(out);
                self.changed(out);
            }
            Err(why) if first => self.failed = Some(format!("Couldn't open it: {why}")),
            Err(_) => {}
        }
    }

    pub fn typed(&mut self, from: usize, to: usize, text: &str, out: &mut Vec<Cmd>) {
        if !(from <= to && self.text.is_char_boundary(from) && self.text.is_char_boundary(to)) {
            return;
        }
        self.applied(from, to, text);
        self.changed(out);
    }

    fn applied(&mut self, from: usize, to: usize, text: &str) {
        self.text.replace_range(from..to, text);
        let (a, b) = self.selected;
        self.selected = (moved(a, from, to, text.len()), moved(b, from, to, text.len()));
    }

    fn changed(&mut self, out: &mut Vec<Cmd>) {
        self.version += 1;
        if self.edited() {
            out.push(Cmd::Wake { after: SAVE_AFTER, tag: format!("save:{}:{}", self.key, self.version) });
        }
    }

    pub fn write(&mut self, out: &mut Vec<Cmd>) {
        self.writing = Some(self.text.clone());
        out.push(Cmd::Write { path: self.path.clone(), text: self.text.clone() });
    }

    pub fn wrote(&mut self, done: Result<(), String>) {
        match done {
            Ok(()) => (self.on_disk, self.failed) = (self.writing.take(), None),
            Err(why) => (self.writing, self.failed) = (None, Some(format!("Couldn't save: {why}"))),
        }
    }

    pub fn edited(&self) -> bool {
        !self.loading && self.on_disk.as_deref() != Some(self.text.as_str())
    }

    pub fn look(&mut self, out: &mut Vec<Cmd>) {
        match self.writing.is_none() {
            true => {
                self.looking = true;
                out.push(Cmd::Read(self.path.clone()));
            }
            false => out.push(Cmd::Wake { after: LOOK_EVERY, tag: format!("look:{}", self.key) }),
        }
    }

    pub fn go_to_place(&mut self, focused: bool, out: &mut Vec<Cmd>) {
        let Some((line, character)) = self.at.take() else { return };
        let start = self.text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(self.text.len());
        let row = self.text[start..].split('\n').next().unwrap_or_default();
        let mut units = 0;
        let within = row.char_indices().find(|(_, c)| {
            units += c.len_utf16();
            units > character
        });
        let at = start + within.map_or(row.len(), |(ix, _)| ix);
        self.selected = (at, at);
        out.push(Cmd::Select { id: self.field(), from: at, to: at });
        if focused {
            out.push(Cmd::FocusField(self.field()));
        }
    }

    pub fn place(&self) -> (usize, usize) {
        let at = self.selected.1.min(self.text.len());
        let before = &self.text[..self.text.floor_char_boundary(at)];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap_or_default().chars().count() + 1;
        (line, column)
    }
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

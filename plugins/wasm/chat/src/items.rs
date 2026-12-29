use serde_json::{Value, json};
use tau_protocol::calls::{Call, files, shell};
use tau_protocol::size;
use tau_protocol::{Color, Node, Text, div, elapsed};

use crate::source;

/// A tool's output, folded, shows this many lines.
const FOLDED_LINES: usize = 8;
const FOLDED_DIFF: usize = 24;

pub enum Item {
    User(String),
    /// What the model said, in Typst.
    Reply(String),
    Thought {
        text: String,
        open: bool,
    },
    Tool(Tool),
    Error(String),
    Note(String),
}

pub struct Tool {
    pub id: String,
    pub name: String,
    /// The command it uses, by its full name (`files.read`), if it's one of tau's.
    pub command: Option<String>,
    /// What it was given.
    pub input: Value,
    pub summary: String,
    /// Whether what it said was a picture.
    pub image: bool,
    pub output: Option<(String, bool)>,
    pub diff: Option<String>,
    pub open: bool,
    pub started: u64,
    /// How long it ran, once it's done.
    pub took: Option<u64>,
}

impl Item {
    pub fn node(&self, ix: usize) -> Node {
        let line = |child: Node| div().pad(4, 0).child(child).into();
        match self {
            Item::User(text) => div().fill(Color::User).pad(12, 8).round(6).child(Node::Typst { source: source::plain(text), whole: true }).into(),
            Item::Reply(text) => line(Node::Typst { source: text.clone(), whole: false }),
            Item::Error(text) => line(said(text).color(Color::Danger).into()),
            Item::Note(text) => line(said(text).color(Color::Dim).size(size::SMALL).into()),
            Item::Tool(tool) => tool.node(ix),
            Item::Thought { text, open } => {
                let shown = if *open { text.trim().to_string() } else { first_line(text.trim()) };
                div()
                    .row()
                    .gap(8)
                    .pad(4, 0)
                    .size(size::SMALL)
                    .press(format!("toggle:{ix}"))
                    .child(said("thought").color(Color::Dim).width(66))
                    .child(said(&shown).color(Color::Muted).grow())
                    .into()
            }
        }
    }

    pub fn save(&self) -> Value {
        match self {
            Item::User(text) => json!({ "user": text }),
            Item::Reply(text) => json!({ "assistant": text }),
            Item::Thought { text, .. } => json!({ "thinking": text }),
            Item::Tool(Tool { id, name, command, input, summary, image, output, diff, took, .. }) => {
                let mut saved = json!({ "tool": name, "id": id, "summary": summary, "output": output, "diff": diff, "took_ms": took });
                if let Some(command) = command {
                    (saved["command"], saved["input"]) = (json!(command), input.clone());
                }
                if *image {
                    saved["image"] = json!(true);
                }
                saved
            }
            Item::Error(text) => json!({ "error": text }),
            Item::Note(text) => json!({ "note": text }),
        }
    }

    pub fn load(saved: &Value) -> Option<Item> {
        let text = |key: &str| saved[key].as_str().map(str::to_string);
        if let Some(name) = text("tool") {
            let output = saved["output"][0].as_str().map(|out| (out.to_string(), saved["output"][1] == true));
            let took = Some(saved["took_ms"].as_u64().unwrap_or(0));
            let (command, input, image) = (text("command"), saved["input"].clone(), saved["image"] == true);
            let tool =
                Tool { id: text("id")?, name, command, input, summary: text("summary")?, image, output, diff: text("diff"), open: false, started: 0, took };
            return Some(Item::Tool(tool));
        }
        text("user")
            .map(Item::User)
            .or_else(|| text("assistant").map(Item::Reply))
            .or_else(|| text("thinking").map(|text| Item::Thought { text, open: false }))
            .or_else(|| text("error").map(Item::Error))
            .or_else(|| text("note").map(Item::Note))
    }
}

impl Tool {
    fn node(&self, ix: usize) -> Node {
        let command = if self.open { self.summary.clone() } else { first_line(&self.summary) };
        let clock: Node = match self.took {
            Some(took) => said(&elapsed(took, true)).color(Color::Dim).width(66).into(),
            None => div().color(Color::Dim).child(Node::Clock { since: self.started }).into(),
        };
        let lang = self.called::<shell::Bash>().is_some().then_some("bash");
        let links: Vec<(String, String)> = self.named().into_iter().enumerate().map(|(k, (word, _))| (word, format!("open:{ix}:{k}"))).collect();
        let command = Node::Typst { source: source::headed(&self.name, &source::linked(&command, lang, "accent", &links)), whole: true };
        let head = div().row().gap(8).child(command).child(clock);
        let mut tool = div().pad(12, 8).mono().press(format!("toggle:{ix}")).child(head);
        if let Some(diff) = &self.diff {
            let path = self.path();
            let lang = path.as_deref().and_then(extension);
            let (text, more) = self.folded(diff, FOLDED_DIFF);
            let path = self.file().map(|(path, _)| path);
            let shown = Node::Typst { source: source::diff(&text, lang, path.as_deref()), whole: true };
            tool = tool.child(div().fill(Color::Background).pad(8, 4).round(3).child(shown).children(more));
        } else if let Some((output, _)) = self.output.as_ref().filter(|(out, _)| !out.is_empty()) {
            let (text, more) = self.folded(output, FOLDED_LINES);
            let error = matches!(self.output, Some((_, true)));
            let source = match self.file().filter(|_| self.called::<files::Read>().is_some() && !self.image) {
                Some((path, first)) => source::file_lines(&text, "muted", &path, first, language(std::slice::from_ref(&path))),
                None => source::code(&text, self.opens_shown().filter(|_| !error).as_deref().and_then(|paths| language(paths)), "muted"),
            };
            let shown = Node::Typst { source, whole: true };
            tool = tool.child(div().child(shown).children(more));
        }
        if let Some(path) = self.picture() {
            tool = tool.child(Node::Typst { source: source::picture(&path), whole: true });
        }
        let fill = match self.output {
            None => Color::Pending,
            Some((_, false)) => Color::Passed,
            Some((_, true)) => Color::Failed,
        };
        tool.gap(4).fill(fill).into()
    }

    /// What it was given, as `C`'s input, if it uses `C`.
    pub fn called<C: Call>(&self) -> Option<C> {
        (self.command.as_deref() == Some(C::COMMAND)).then(|| C::read(self.input.clone()).ok()).flatten()
    }

    fn opens_shown(&self) -> Option<Vec<String>> {
        self.called::<shell::Bash>().map(|_| self.opens()).filter(|paths| !paths.is_empty())
    }

    pub fn opens(&self) -> Vec<String> {
        self.named().into_iter().map(|(_, path)| path).collect()
    }

    /// The files the call names: each as it's written in it, and its path.
    fn named(&self) -> Vec<(String, String)> {
        if let Some(bash) = self.called::<shell::Bash>() {
            return shown_files(&bash.command);
        }
        self.path().filter(|path| path.starts_with('/') || path.starts_with("~/")).map(|path| (path.clone(), path)).into_iter().collect()
    }

    /// The file it reads, edits or writes.
    fn path(&self) -> Option<String> {
        let read = || self.called::<files::Read>().map(|read| read.path);
        let edit = || self.called::<files::Edit>().map(|edit| edit.path);
        read().or_else(edit).or_else(|| self.called::<files::Write>().map(|write| write.path))
    }

    /// The file the call showed or changed, and its first line shown.
    pub fn file(&self) -> Option<(String, usize)> {
        if matches!(self.output, Some((_, true))) {
            return None;
        }
        let first = self.called::<files::Read>().and_then(|read| read.offset).map_or(1, |offset| offset.max(1) as usize);
        Some((self.path()?, first))
    }

    /// The picture it showed.
    fn picture(&self) -> Option<String> {
        let (_, false) = self.output.as_ref()? else { return None };
        self.image.then(|| self.called::<files::Read>().map(|read| read.path)).flatten()
    }

    fn folded(&self, text: &str, most: usize) -> (String, Option<Text>) {
        let lines: Vec<&str> = text.lines().collect();
        if self.open || lines.len() <= most {
            return (text.to_string(), None);
        }
        let more = format!("… {} more lines (click to show)", lines.len() - most);
        (lines[..most].join("\n"), Some(said(&more).color(Color::Dim)))
    }
}

const MOST_OPENED: usize = 4;

fn extension(path: &str) -> Option<&str> {
    std::path::Path::new(path).extension().and_then(|e| e.to_str()).filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn language(paths: &[String]) -> Option<&str> {
    let first = extension(paths.first()?)?;
    paths.iter().all(|path| extension(path) == Some(first)).then_some(first).filter(|e| !matches!(*e, "txt" | "log" | "csv"))
}

fn words(command: &str) -> Vec<String> {
    let (mut words, mut word, mut quote, mut any) = (vec![], String::new(), None, false);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"'), '\\') => word.extend(chars.next()),
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => (quote, any) = (Some(c), true),
            (None, '\\') => word.extend(chars.next()),
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    words
}

fn shown_files(command: &str) -> Vec<(String, String)> {
    let mut dir: Option<String> = None;
    let mut found: Vec<(String, String)> = vec![];
    let parts = command.split(['\n', ';', '|', '&']).filter(|part| !part.trim().is_empty());
    for part in parts {
        let words = words(part.trim());
        let Some(first) = words.first() else { continue };
        let args = &words[1..];
        if first == "cd" {
            let to = args.first().map_or("~", String::as_str);
            dir = match to {
                _ if to.starts_with('/') || to == "~" || to.starts_with("~/") => Some(to.to_string()),
                _ => dir.map(|dir| format!("{}/{to}", dir.trim_end_matches('/'))),
            };
            continue;
        }
        let program = first.rsplit('/').next().unwrap_or(first);
        if !matches!(program, "cat" | "head" | "tail" | "less" | "more" | "bat" | "nl" | "sed") {
            continue;
        }
        let mut script = program == "sed" && !args.iter().any(|arg| arg == "-e" || arg == "-f");
        let mut skip = false;
        for arg in args {
            if std::mem::take(&mut skip) {
                continue;
            }
            let redirect = arg.trim_start_matches(|c: char| c.is_ascii_digit());
            let takes = match program {
                "head" | "tail" => matches!(arg.as_str(), "-n" | "-c"),
                "sed" => matches!(arg.as_str(), "-e" | "-f"),
                _ => false,
            };
            match arg.as_str() {
                _ if takes => skip = true,
                _ if redirect.starts_with(['>', '<']) => skip = redirect.trim_matches(['>', '<', '&']).is_empty(),
                _ if arg.starts_with('-') || arg.starts_with('+') => {}
                _ if std::mem::take(&mut script) => {}
                _ if arg.contains(['*', '?', '$', '`']) => {}
                _ => {
                    let path = match (arg.starts_with('/') || arg.starts_with("~/"), &dir) {
                        (true, _) => Some(arg.clone()),
                        (false, Some(dir)) => Some(format!("{}/{}", dir.trim_end_matches('/'), arg.trim_start_matches("./"))),
                        (false, None) => None,
                    };
                    if let Some(path) = path.filter(|path| !found.iter().any(|(_, seen)| seen == path)) {
                        found.push((arg.clone(), path));
                    }
                }
            }
        }
    }
    found.truncate(MOST_OPENED);
    found
}

fn said(text: &str) -> Text {
    tau_protocol::text(text)
}

fn first_line(text: &str) -> String {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() { format!("{first} …") } else { first.to_string() }
}

pub fn save_all<S: serde::Serializer>(items: &[Item], serializer: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize;
    items.iter().map(Item::save).collect::<Vec<Value>>().serialize(serializer)
}

pub fn load_all<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Item>, D::Error> {
    use serde::Deserialize;
    Ok(Vec::<Value>::deserialize(deserializer)?.iter().filter_map(Item::load).collect())
}

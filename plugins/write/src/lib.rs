//! Write: a Typst document, written in an editor, typeset beside it as it's written.
//!
//! The document is a file the user picks (Open), or one they name when it's first saved (⌘S):
//! tau lets this plugin read and write only those. An agent helps, asked below the text: it
//! sees the document as it is with every question, and what's selected in it, and changes it
//! only through `edit`, each change shown as a diff the user accepts or rejects.

#[cfg(target_arch = "wasm32")]
mod guest;

use serde_json::{Value, json};
use tau_protocol::{Command, Effect, Event, Fill, Frame, Heard, Key, MAIN, Node, Pick, Plugin, Round, Setup, Text, Tone, Tool};

/// The editor's field, and the one to ask the agent in.
const TEXT: &str = "text";
const ASK: &str = "ask";

const INSTRUCTIONS: &str = "You help the user write a Typst document. With each message you're given the document as it is \
     then, and what the user has selected in it.\n\
     - To change the document, call `edit`: `old` is text exactly as it is in the document, with enough around it to be found \
     only once, and `new` is what it's to be. An empty `old` adds `new` at the end.\n\
     - Make several small edits rather than one that rewrites a lot.\n\
     - The user accepts or rejects each edit. A rejected one comes back as an error: don't make it again unless asked.\n\
     - Reply briefly, in Typst markup, about what you changed or what you think; don't repeat the document.";

fn agent(command: Command) -> Effect {
    Effect::Agent(MAIN, command)
}

fn edit_tool() -> Tool {
    Tool {
        name: "edit".into(),
        description: "Change the document: `old` (exactly as it is in the document, found only once) becomes `new`. The user accepts or rejects it.".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "old": { "type": "string", "description": "Text as it is in the document; empty to add at the end" },
                "new": { "type": "string", "description": "What it's to be" },
            },
            "required": ["old", "new"],
        })
        .to_string(),
    }
}

/// An edit the agent's asked to make, waiting for the user.
#[derive(Clone, Debug, PartialEq)]
struct Proposal {
    call: String,
    old: String,
    new: String,
}

/// What a file's being picked for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Picking {
    Open,
    Save,
}

#[derive(Default)]
pub struct Write {
    path: Option<String>,
    text: String,
    /// The text as the file has it, as far as is known.
    on_disk: Option<String>,
    /// Being written: when it is, that's what's on disk.
    writing: Option<String>,
    /// What was restored hadn't been saved: the file's read, but the text stays.
    restored: bool,
    selected: (usize, usize),
    preview: bool,
    picking: Option<Picking>,
    asking: bool,
    reply: String,
    proposals: Vec<Proposal>,
    failed: Option<String>,
    laid: Option<Node>,
}

impl Plugin for Write {
    fn name(&self) -> &str {
        "write"
    }

    fn save(&self) -> Option<String> {
        if self.path.is_none() && self.text.is_empty() {
            return None;
        }
        let mut saved = json!({ "path": self.path, "preview": self.preview, "selected": [self.selected.0, self.selected.1] });
        if self.edited() {
            saved["text"] = json!(self.text);
        }
        Some(saved.to_string())
    }

    fn handle(&mut self, event: Event, _now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => self.open(saved, &mut out),
            Event::Edited { field, from, to, text } if field == TEXT => {
                if from <= to && to <= self.text.len() && self.text.is_char_boundary(from) && self.text.is_char_boundary(to) {
                    self.text.replace_range(from..to, &text);
                }
                self.typeset(&mut out);
            }
            Event::Selected { field, from, to } if field == TEXT => self.selected = (from, to),
            Event::Key { key: Key::Save, .. } => self.write(&mut out),
            Event::Key { field, key: Key::Escape } if field.as_deref() == Some(ASK) && self.asking => out.push(agent(Command::Cancel)),
            Event::Entered { field, text, .. } if field == ASK && !text.trim().is_empty() => {
                out.push(Effect::SetField { id: ASK.into(), text: String::new() });
                if self.asking {
                    out.push(agent(Command::Steer(text)));
                } else {
                    (self.asking, self.reply, self.failed) = (true, String::new(), None);
                    out.push(agent(Command::Run(self.prompt(&text))));
                }
            }
            Event::Pressed(what) => self.press(&what, &mut out),
            Event::Picked(picked) => match (self.picking.take(), picked) {
                (Some(Picking::Open), Some(path)) => {
                    self.path = Some(path.clone());
                    out.push(Effect::Read(path));
                }
                (Some(Picking::Save), Some(path)) => {
                    self.path = Some(path);
                    self.write(&mut out);
                }
                _ => {}
            },
            Event::Read { path, text } if Some(&path) == self.path.as_ref() => match text {
                Ok(text) => {
                    self.on_disk = Some(text.clone());
                    if !std::mem::take(&mut self.restored) {
                        self.text = text.clone();
                        out.push(Effect::SetField { id: TEXT.into(), text });
                    }
                    out.extend([Effect::Describe(format!("Write: {}", self.name_of())), Effect::Save]);
                    self.typeset(&mut out);
                }
                Err(why) => self.failed = Some(format!("Couldn't open it: {why}")),
            },
            Event::Wrote { path, done } if Some(&path) == self.path.as_ref() => match done {
                Ok(()) => {
                    self.on_disk = self.writing.take();
                    out.extend([Effect::Describe(format!("Write: {}", self.name_of())), Effect::Save]);
                }
                Err(why) => self.failed = Some(format!("Couldn't save it: {why}")),
            },
            Event::Agent(MAIN, heard) => self.hear(heard, &mut out),
            Event::Closing => {
                if self.edited() && self.path.is_some() {
                    self.write(&mut out);
                }
                out.extend([agent(Command::Cancel), Effect::Save]);
            }
            _ => {}
        }
        let layout = self.layout();
        if self.laid.as_ref() != Some(&layout) {
            self.laid = Some(layout.clone());
            out.insert(0, Effect::Layout(layout));
        }
        out
    }
}

impl Write {
    fn open(&mut self, saved: Option<String>, out: &mut Vec<Effect>) {
        let setup = Setup { instructions: INSTRUCTIONS.into(), tools: Some(vec![]), offered: vec![edit_tool()], approve: false };
        out.push(agent(Command::Create(setup)));
        let saved: Value = saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        self.path = saved["path"].as_str().map(str::to_string);
        self.preview = saved["preview"].as_bool().unwrap_or(true);
        if let Some(text) = saved["text"].as_str() {
            (self.text, self.restored) = (text.to_string(), self.path.is_some());
            out.push(Effect::SetField { id: TEXT.into(), text: self.text.clone() });
            self.typeset(out);
        }
        if let Some(path) = &self.path {
            out.push(Effect::Read(path.clone()));
        }
    }

    fn press(&mut self, what: &str, out: &mut Vec<Effect>) {
        match what {
            "open" if self.edited() => self.failed = Some("Save this first (⌘S), or open it in a new session".into()),
            "open" => {
                self.picking = Some(Picking::Open);
                out.push(Effect::Pick(Pick::File));
            }
            "new" => out.push(Effect::Go(tau_protocol::Target::New("write".into()))),
            "save" => self.write(out),
            "preview" => {
                self.preview = !self.preview;
                self.typeset(out);
                out.push(Effect::Save);
            }
            "accept all" => {
                for proposal in std::mem::take(&mut self.proposals) {
                    self.accept(proposal, out);
                }
            }
            _ => {
                let Some((verdict, call)) = what.split_once(':') else { return };
                let Some(ix) = self.proposals.iter().position(|p| p.call == call) else { return };
                let proposal = self.proposals.remove(ix);
                match verdict {
                    "accept" => self.accept(proposal, out),
                    _ => out.push(agent(Command::Return { call: proposal.call, result: Err("The user rejected this edit.".into()) })),
                }
            }
        }
    }

    fn hear(&mut self, heard: Heard, out: &mut Vec<Effect>) {
        match heard {
            Heard::Text(text) => self.reply.push_str(&text),
            Heard::Error(why) => self.reply.push_str(&format!("\n\n_Failed: {why}_")),
            Heard::Asks { call, name, input } => {
                let input: Value = serde_json::from_str(&input).unwrap_or_default();
                let (old, new) = (input["old"].as_str(), input["new"].as_str());
                let found = match (name.as_str(), old, new) {
                    ("edit", Some(old), Some(_)) => self.find(old).map(|_| ()),
                    ("edit", ..) => Err("`edit` needs `old` and `new`.".into()),
                    _ => Err(format!("There's no tool `{name}`.")),
                };
                match found {
                    Ok(()) => self.proposals.push(Proposal { call, old: old.unwrap_or_default().into(), new: new.unwrap_or_default().into() }),
                    Err(why) => out.push(agent(Command::Return { call, result: Err(why) })),
                }
            }
            Heard::Done { .. } => {
                (self.asking, self.proposals) = (false, vec![]);
                out.extend([Effect::Save, Effect::YourTurn]);
            }
            _ => {}
        }
    }

    /// Where `old` is in the text: it's to be there once (empty: the end).
    fn find(&self, old: &str) -> Result<usize, String> {
        if old.is_empty() {
            return Ok(self.text.len());
        }
        match self.text.match_indices(old).count() {
            1 => Ok(self.text.find(old).unwrap_or_default()),
            0 => Err("`old` isn't in the document as it is now.".into()),
            n => Err(format!("`old` is in the document {n} times: give more of what's around it.")),
        }
    }

    fn accept(&mut self, proposal: Proposal, out: &mut Vec<Effect>) {
        let result = self.find(&proposal.old).map(|at| {
            let to = at + proposal.old.len();
            self.text.replace_range(at..to, &proposal.new);
            out.push(Effect::Edit { id: TEXT.into(), from: at, to, text: proposal.new.clone() });
            self.typeset(out);
            "Done.".to_string()
        });
        out.push(agent(Command::Return { call: proposal.call, result }));
    }

    fn write(&mut self, out: &mut Vec<Effect>) {
        match &self.path {
            Some(path) => {
                self.writing = Some(self.text.clone());
                out.push(Effect::Write { path: path.clone(), text: self.text.clone() });
            }
            None => {
                self.picking = Some(Picking::Save);
                out.push(Effect::Pick(Pick::New("Untitled.typ".into())));
            }
        }
    }

    fn typeset(&self, out: &mut Vec<Effect>) {
        if self.preview {
            out.push(Effect::Show { block: 0, node: Node::Document(self.text.clone()), growing: false });
        }
    }

    /// What the agent's asked: the question, with the document and what's selected in it.
    fn prompt(&self, question: &str) -> String {
        let (from, to) = self.selected;
        let selected = self.text.get(from.min(to)..to.max(from)).filter(|s| !s.is_empty());
        let selected = selected.map_or_else(|| "Nothing's selected.".to_string(), |s| format!("Selected:\n````\n{s}\n````"));
        format!("The document, {}, as it is now:\n````typst\n{}\n````\n{selected}\n\n{question}", self.name_of(), self.text)
    }

    fn edited(&self) -> bool {
        self.on_disk.as_deref() != Some(self.text.as_str()) && !(self.path.is_none() && self.text.is_empty())
    }

    fn name_of(&self) -> String {
        self.path.as_deref().map_or("Untitled", |path| path.rsplit('/').next().unwrap_or(path)).to_string()
    }

    fn layout(&self) -> Node {
        let text = |text: &str, tone| Node::Text(Text { text: text.into(), tone: Some(tone), small: true, ..Text::default() });
        let button = |label: &str, press: &str| Node::Button { label: label.into(), press: press.into() };
        let editor = Node::Editor { id: TEXT.into(), mono: false };
        let main = match self.preview {
            true => Node::Split(vec![editor, Node::Blocks { empty: None }]),
            false => editor,
        };
        let mut footer = vec![];
        if !self.reply.trim().is_empty() {
            footer.push(Node::Typst(self.reply.trim().to_string()));
        }
        for proposal in &self.proposals {
            let diff: Vec<String> = proposal.old.lines().map(|l| format!("-{l}")).chain(proposal.new.lines().map(|l| format!("+{l}"))).collect();
            let choose = Node::Row { children: vec![button("Accept", &format!("accept:{}", proposal.call)), button("Reject", &format!("reject:{}", proposal.call))], gap: 4, center: true };
            let shown = Node::Frame(Frame {
                children: vec![Node::Diff { text: diff.join("\n"), lang: Some("typ".into()) }, choose],
                fill: Some(Fill::Background),
                pad: (8, 6),
                gap: 4,
                round: Round::Medium,
                ..Frame::default()
            });
            footer.push(shown);
        }
        if self.proposals.len() > 1 {
            footer.push(Node::Row { children: vec![button("Accept all", "accept all")], gap: 4, center: true });
        }
        let placeholder = if self.asking { "Tell it more… (Esc stops it)" } else { "Ask for a change, or about what's selected…" };
        footer.push(Node::Field { id: ASK.into(), placeholder: placeholder.into() });
        let rule = Some(if self.asking { Tone::Accent } else { Tone::Border });
        let footer = Node::Frame(Frame { children: footer, fill: Some(Fill::Surface), pad: (16, 10), gap: 8, rule, ..Frame::default() });
        let mut bar = vec![text(&self.name_of(), Tone::Muted)];
        if self.edited() {
            bar.push(text("edited", Tone::Dim));
        }
        if let Some(failed) = &self.failed {
            bar.push(text(failed, Tone::Danger));
        }
        bar.push(Node::Text(Text { grow: true, ..Text::default() }));
        bar.extend([button("Open", "open"), button("New", "new"), button("Save", "save")]);
        bar.push(button(if self.preview { "Hide preview" } else { "Preview" }, "preview"));
        bar.push(Node::Beside);
        let bar = Node::Frame(Frame { children: vec![Node::Row { children: bar, gap: 12, center: true }], fill: Some(Fill::Surface), pad: (16, 4), ..Frame::default() });
        Node::Column(vec![main, footer, bar])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opened(write: &mut Write, saved: Option<Value>) -> Vec<Effect> {
        write.handle(Event::Opened { saved: saved.map(|s| s.to_string()) }, 0)
    }

    fn typed(write: &mut Write, from: usize, to: usize, text: &str) {
        write.handle(Event::Edited { field: TEXT.into(), from, to, text: text.into() }, 0);
    }

    fn asks(write: &mut Write, call: &str, old: &str, new: &str) -> Vec<Effect> {
        let input = json!({ "old": old, "new": new }).to_string();
        write.handle(Event::Agent(MAIN, Heard::Asks { call: call.into(), name: "edit".into(), input }), 0)
    }

    fn returned(effects: &[Effect]) -> Option<&Result<String, String>> {
        effects.iter().find_map(|e| if let Effect::Agent(MAIN, Command::Return { result, .. }) = e { Some(result) } else { None })
    }

    #[test]
    fn a_file_picked_is_read_written_and_reopened() {
        let mut write = Write::default();
        let effects = opened(&mut write, None);
        assert!(matches!(effects[0], Effect::Layout(_)), "laid out first, so the editor's there to set");
        assert!(write.handle(Event::Pressed("open".into()), 0).contains(&Effect::Pick(Pick::File)));
        assert!(write.handle(Event::Picked(Some("/d/a.typ".into())), 0).contains(&Effect::Read("/d/a.typ".into())));
        let read = write.handle(Event::Read { path: "/d/a.typ".into(), text: Ok("= Hi".into()) }, 0);
        assert!(read.contains(&Effect::SetField { id: TEXT.into(), text: "= Hi".into() }));
        assert!(read.contains(&Effect::Show { block: 0, node: Node::Document("= Hi".into()), growing: false }));
        typed(&mut write, 4, 4, " there");
        assert!(write.edited());
        let saved = write.save().unwrap();
        let wrote = write.handle(Event::Key { field: Some(TEXT.into()), key: Key::Save }, 0);
        assert!(wrote.contains(&Effect::Write { path: "/d/a.typ".into(), text: "= Hi there".into() }));
        write.handle(Event::Wrote { path: "/d/a.typ".into(), done: Ok(()) }, 0);
        assert!(!write.edited());

        let mut again = Write::default();
        let effects = opened(&mut again, serde_json::from_str(&saved).ok());
        assert!(effects.contains(&Effect::SetField { id: TEXT.into(), text: "= Hi there".into() }), "what wasn't saved comes back");
        let read = again.handle(Event::Read { path: "/d/a.typ".into(), text: Ok("= Hi".into()) }, 0);
        assert!(!read.iter().any(|e| matches!(e, Effect::SetField { id, .. } if id == TEXT)), "and isn't replaced by the file");
        assert!(again.edited());
    }

    #[test]
    fn a_new_document_is_named_when_first_saved() {
        let mut write = Write::default();
        opened(&mut write, None);
        typed(&mut write, 0, 0, "x");
        assert!(write.handle(Event::Key { field: Some(TEXT.into()), key: Key::Save }, 0).contains(&Effect::Pick(Pick::New("Untitled.typ".into()))));
        let wrote = write.handle(Event::Picked(Some("/d/new.typ".into())), 0);
        assert!(wrote.contains(&Effect::Write { path: "/d/new.typ".into(), text: "x".into() }));
    }

    #[test]
    fn the_agents_edits_wait_for_the_user() {
        let mut write = Write::default();
        opened(&mut write, None);
        typed(&mut write, 0, 0, "one two two");
        write.handle(Event::Selected { field: TEXT.into(), from: 0, to: 3 }, 0);
        let asked = write.handle(Event::Entered { field: ASK.into(), text: "better".into(), when: tau_protocol::When::Next }, 0);
        let prompt = asked.iter().find_map(|e| if let Effect::Agent(MAIN, Command::Run(p)) = e { Some(p.clone()) } else { None }).unwrap();
        assert!(prompt.contains("one two two") && prompt.contains("Selected:\n````\none\n````"));

        assert!(matches!(returned(&asks(&mut write, "a", "two", "2")), Some(Err(why)) if why.contains("2 times")));
        assert!(matches!(returned(&asks(&mut write, "b", "three", "3")), Some(Err(_))));
        assert_eq!(returned(&asks(&mut write, "c", "one", "1")), None, "waits for the user");
        asks(&mut write, "d", "two two", "2 2");
        assert_eq!(write.proposals.len(), 2);

        let accepted = write.handle(Event::Pressed("accept:c".into()), 0);
        assert!(accepted.contains(&Effect::Edit { id: TEXT.into(), from: 0, to: 3, text: "1".into() }));
        assert_eq!(returned(&accepted), Some(&Ok("Done.".into())));
        let rejected = write.handle(Event::Pressed("reject:d".into()), 0);
        assert!(matches!(returned(&rejected), Some(Err(_))));
        assert_eq!(write.text, "1 two two");
    }
}

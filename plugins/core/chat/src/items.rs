use serde_json::{Value, json};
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
    Tool(Tool),
    Error(String),
    Note(String),
}

pub struct Tool {
    pub id: String,
    pub name: String,
    pub summary: String,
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
        }
    }

    pub fn save(&self) -> Value {
        match self {
            Item::User(text) => json!({ "user": text }),
            Item::Reply(text) => json!({ "assistant": text }),
            Item::Tool(Tool { id, name, summary, output, diff, took, .. }) => {
                json!({ "tool": name, "id": id, "summary": summary, "output": output, "diff": diff, "took_ms": took })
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
            let tool = Tool { id: text("id")?, name, summary: text("summary")?, output, diff: text("diff"), open: false, started: 0, took };
            return Some(Item::Tool(tool));
        }
        text("user")
            .map(Item::User)
            .or_else(|| text("assistant").map(Item::Reply))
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
        let lang = (self.name == "bash").then_some("bash");
        let command = Node::Typst { source: source::headed(&self.name, &source::code(&command, lang, "accent")), whole: true };
        let head = div().row().gap(8).child(command).child(clock);
        let mut tool = div().pad(12, 8).mono().press(format!("toggle:{ix}")).child(head);
        if let Some(diff) = &self.diff {
            let lang = std::path::Path::new(&self.summary).extension().and_then(|e| e.to_str());
            let (text, more) = self.folded(diff, FOLDED_DIFF);
            let shown = Node::Typst { source: source::diff(&text, lang), whole: true };
            tool = tool.child(div().fill(Color::Background).pad(8, 4).round(3).child(shown).children(more));
        } else if let Some((output, _)) = self.output.as_ref().filter(|(out, _)| !out.is_empty()) {
            let (text, more) = self.folded(output, FOLDED_LINES);
            let shown = Node::Typst { source: source::code(&text, None, "muted"), whole: true };
            tool = tool.child(div().child(shown).children(more));
        }
        if let Some(path) = self.picture() {
            tool = tool.child(Node::Typst { source: source::picture(path), whole: true });
        }
        let fill = match self.output {
            None => Color::Pending,
            Some((_, false)) => Color::Passed,
            Some((_, true)) => Color::Failed,
        };
        tool.gap(4).fill(fill).into()
    }

    fn picture(&self) -> Option<&str> {
        let (output, false) = self.output.as_ref()? else { return None };
        if !self.name.ends_with("read") || !output.ends_with("shown to you.") {
            return None;
        }
        output.rsplit_once(": an image (").map(|(path, _)| path)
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

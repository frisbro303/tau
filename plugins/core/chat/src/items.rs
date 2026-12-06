use serde_json::{Value, json};
use tau_protocol::{Fill, Frame, Node, Round, Text, Tone, elapsed};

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
        let plain = |text: &str, tone, small| Node::Text(Text { text: text.into(), tone, small, ..Text::default() });
        let line = |child| Node::Frame(Frame { children: vec![child], pad: (4, 0), ..Frame::default() });
        match self {
            Item::User(text) => {
                Node::Frame(Frame { children: vec![plain(text, None, false)], fill: Some(Fill::User), pad: (12, 8), round: Round::Medium, ..Frame::default() })
            }
            Item::Reply(text) => line(Node::Typst(text.clone())),
            Item::Error(text) => line(plain(text, Some(Tone::Danger), false)),
            Item::Note(text) => line(plain(text, Some(Tone::Dim), true)),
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
        let clock = match self.took {
            Some(took) => Node::Text(Text { text: elapsed(took, true), tone: Some(Tone::Dim), room: 9, ..Text::default() }),
            None => Node::Since { before: String::new(), at: self.started, tone: Tone::Dim },
        };
        let name = Text { text: self.name.clone(), tone: Some(Tone::Foreground), bold: true, ..Text::default() };
        let lang = (self.name == "bash").then(|| "bash".to_string());
        let mut children =
            vec![Node::Row { children: vec![Node::Text(name), Node::Code { text: command, lang, tone: Tone::Accent }, clock], gap: 8, center: false }];
        if let Some(diff) = &self.diff {
            let lang = std::path::Path::new(&self.summary).extension().and_then(|e| e.to_str()).map(str::to_string);
            let (text, more) = self.folded(diff, FOLDED_DIFF);
            let inside = [Some(Node::Diff { text, lang }), more].into_iter().flatten().collect();
            children.push(Node::Frame(Frame { children: inside, fill: Some(Fill::Background), pad: (8, 4), top: 4, round: Round::Small, ..Frame::default() }));
        } else if let Some((output, _)) = self.output.as_ref().filter(|(out, _)| !out.is_empty()) {
            let (text, more) = self.folded(output, FOLDED_LINES);
            let inside = [Some(Node::Code { text, lang: None, tone: Tone::Muted }), more].into_iter().flatten().collect();
            children.push(Node::Frame(Frame { children: inside, top: 4, ..Frame::default() }));
        }
        let fill = match self.output {
            None => Fill::Pending,
            Some((_, false)) => Fill::Success,
            Some((_, true)) => Fill::Failure,
        };
        Node::Frame(Frame { children, fill: Some(fill), pad: (12, 8), mono: true, press: Some(format!("toggle:{ix}")), ..Frame::default() })
    }

    fn folded(&self, text: &str, most: usize) -> (String, Option<Node>) {
        let lines: Vec<&str> = text.lines().collect();
        if self.open || lines.len() <= most {
            return (text.to_string(), None);
        }
        let more = format!("… {} more lines (click to show)", lines.len() - most);
        (lines[..most].join("\n"), Some(Node::Text(Text { text: more, tone: Some(Tone::Dim), ..Text::default() })))
    }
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

//! `ask`: questions answered by an agent that has no tools, so it can only talk. A session
//! plugin, against `wit/session.wit`: it's told what happens, and says what to show and do.

use std::cell::RefCell;

use serde_json::{Value, json};
use tau_protocol::{Command, Effect, Event, Fill, Frame, Heard, Key, Node, Round, Scroll, Setup, Text, Tone};

wit_bindgen::generate!({ path: "../../wit", world: "session" });

#[derive(Default)]
struct Ask {
    said: Vec<(String, String)>,
    asking: bool,
}

thread_local! {
    static ASK: RefCell<Ask> = RefCell::default();
}

fn question(text: &str) -> Node {
    let text = Node::Text(Text { text: text.into(), ..Text::default() });
    Node::Frame(Frame { children: vec![text], fill: Some(Fill::User), pad: (12, 8), round: Round::Medium, ..Frame::default() })
}

impl Ask {
    fn show(&self, out: &mut Vec<Effect>) {
        for (ix, (asked, answer)) in self.said.iter().enumerate() {
            out.push(Effect::Show { block: 2 * ix as u64, node: question(asked), growing: false });
            let growing = self.asking && ix + 1 == self.said.len();
            out.push(Effect::Show { block: 2 * ix as u64 + 1, node: Node::Typst(answer.clone()), growing });
        }
    }

    fn handle(&mut self, event: Event) -> Vec<Effect> {
        let mut out = vec![];
        let at = 2 * self.said.len().saturating_sub(1) as u64 + 1;
        match event {
            Event::Opened { saved } => {
                let setup = Setup { instructions: "Answer the user's questions briefly, in Typst markup.".into(), tools: Some(vec![]), ..Setup::default() };
                out.push(Effect::Agent(0, Command::Create(setup)));
                let saved: Value = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                let pairs = saved["said"].as_array().into_iter().flatten();
                self.said = pairs.filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect();
                self.show(&mut out);
            }
            Event::Entered { text, .. } if !self.asking && !text.is_empty() => {
                out.push(Effect::SetField { id: "ask".into(), text: String::new() });
                if self.said.is_empty() {
                    out.push(Effect::Describe(format!("Ask: {}", text.chars().take(50).collect::<String>())));
                }
                self.said.push((text.clone(), String::new()));
                self.asking = true;
                self.show(&mut out);
                out.extend([Effect::Scroll(Scroll::End), Effect::Agent(0, Command::Run(text))]);
            }
            Event::Key { key: Key::Escape, .. } => out.push(Effect::Agent(0, Command::Cancel)),
            Event::Closing => out.push(Effect::Agent(0, Command::Cancel)),
            Event::Agent(0, Heard::Text(text)) => {
                if let Some((_, answer)) = self.said.last_mut() {
                    answer.push_str(&text);
                    out.push(Effect::Append { block: at, text });
                }
            }
            Event::Agent(0, Heard::Error(why)) => {
                if let Some((_, answer)) = self.said.last_mut() {
                    answer.push_str(&format!("\n\n_Failed: {why}_"));
                    self.show(&mut out);
                }
            }
            Event::Agent(0, Heard::Done { .. }) => {
                self.asking = false;
                self.show(&mut out);
                out.extend([Effect::Save, Effect::YourTurn]);
            }
            _ => {}
        }
        out.push(Effect::Layout(self.layout()));
        out
    }

    /// The questions and answers, and a field to ask in.
    fn layout(&self) -> Node {
        let empty = Node::Text(Text { text: "?".into(), tone: Some(Tone::Dim), size: Some(44), ..Text::default() });
        let field = Node::Field { id: "ask".into(), placeholder: "Ask something…".into() };
        let rule = Some(if self.asking { Tone::Accent } else { Tone::Border });
        let footer = Node::Frame(Frame { children: vec![field], fill: Some(Fill::Surface), pad: (16, 12), rule, ..Frame::default() });
        let bar = Node::Frame(Frame {
            children: vec![Node::Row { children: vec![Node::Beside], gap: 12, center: true }],
            fill: Some(Fill::Surface),
            pad: (16, 4),
            ..Frame::default()
        });
        Node::Column(vec![Node::Blocks { empty: Some(Box::new(empty)) }, footer, bar])
    }
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        "ask".into()
    }

    fn handle(event: String, _now: u64) -> String {
        let effects = match serde_json::from_str(&event) {
            Ok(event) => ASK.with_borrow_mut(|ask| ask.handle(event)),
            Err(_) => vec![],
        };
        serde_json::to_string(&effects).unwrap_or_else(|_| "[]".into())
    }

    fn save() -> Option<String> {
        ASK.with_borrow(|ask| (!ask.said.is_empty()).then(|| json!({ "said": ask.said }).to_string()))
    }

    fn pixels(_: String) -> Vec<u8> {
        Vec::new()
    }
}

export!(Exported);

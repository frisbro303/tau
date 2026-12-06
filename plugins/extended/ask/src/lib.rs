//! `ask`: questions answered by an agent that has no tools, so it can only talk. A session
//! plugin written the Elm way, with `tau-sdk`: a model, `update` for what happens, and `view`
//! for what it is.

#[cfg(target_arch = "wasm32")]
mod guest;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tau_protocol::{Command, Effect, Event, Fill, Frame, Heard, Key, Node, Round, Scroll, Setup, Text, Tone};
use tau_sdk::{Agent, App, Block, Cmd, Flags, Msg, View};

#[derive(Default, Serialize, Deserialize)]
pub struct Model {
    said: Vec<(String, String)>,
    asking: bool,
}

pub struct Ask;

impl App for Ask {
    type Model = Model;
    const NAME: &'static str = "ask";

    fn init(_: Flags, saved: Option<Model>) -> (Model, Vec<Cmd>) {
        (saved.unwrap_or_default(), vec![])
    }

    fn update(mut model: Model, msg: Msg, _now: u64) -> (Model, Vec<Cmd>) {
        let mut cmds: Vec<Cmd> = vec![];
        match msg {
            Msg::Event(Event::Entered { text, .. }) if !model.asking && !text.is_empty() => {
                model.said.push((text.clone(), String::new()));
                model.asking = true;
                cmds.extend([Effect::SetField { id: "ask".into(), text: String::new() }, Effect::Scroll(Scroll::End), Effect::Agent(0, Command::Run(text))].map(Cmd::from));
            }
            Msg::Event(Event::Key { key: Key::Escape, .. } | Event::Closing) => cmds.push(Effect::Agent(0, Command::Cancel).into()),
            Msg::Event(Event::Agent(0, Heard::Text(text))) => {
                if let Some((_, answer)) = model.said.last_mut() {
                    answer.push_str(&text);
                }
            }
            Msg::Event(Event::Agent(0, Heard::Error(why))) => {
                if let Some((_, answer)) = model.said.last_mut() {
                    answer.push_str(&format!("\n\n_Failed: {why}_"));
                }
            }
            Msg::Event(Event::Agent(0, Heard::Done { .. })) => {
                model.asking = false;
                cmds.push(Effect::YourTurn.into());
            }
            _ => {}
        }
        (model, cmds)
    }

    fn view(model: &Model) -> View {
        let blocks = model
            .said
            .iter()
            .enumerate()
            .flat_map(|(at, (asked, answer))| {
                let growing = model.asking && at + 1 == model.said.len();
                [
                    Block { id: 2 * at as u64, node: question(asked), growing: false },
                    Block { id: 2 * at as u64 + 1, node: Node::Typst(answer.clone()), growing },
                ]
            })
            .collect();
        let setup = Setup { instructions: "Answer the user's questions briefly, in Typst markup.".into(), tools: Some(vec![]), ..Setup::default() };
        View {
            title: model.said.first().map(|(asked, _)| format!("Ask: {}", asked.chars().take(50).collect::<String>())).unwrap_or_default(),
            listed: true,
            ui: Some(layout(model.asking)),
            blocks,
            agents: vec![Agent { id: 0, setup }],
            ..View::default()
        }
    }

    fn migrate(old: Value) -> Option<Model> {
        let pairs = old["said"].as_array()?;
        let said = pairs.iter().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect();
        Some(Model { said, asking: false })
    }
}

fn question(text: &str) -> Node {
    let text = Node::Text(Text { text: text.into(), ..Text::default() });
    Node::Frame(Frame { children: vec![text], fill: Some(Fill::User), pad: (12, 8), round: Round::Medium, ..Frame::default() })
}

fn layout(asking: bool) -> Node {
    let empty = Node::Text(Text { text: "?".into(), tone: Some(Tone::Dim), size: Some(44), ..Text::default() });
    let field = Node::Field { id: "ask".into(), placeholder: "Ask something…".into() };
    let rule = Some(if asking { Tone::Accent } else { Tone::Border });
    let footer = Node::Frame(Frame { children: vec![field], fill: Some(Fill::Surface), pad: (16, 12), rule, ..Frame::default() });
    Node::Column(vec![Node::Blocks { empty: Some(Box::new(empty)) }, footer])
}

#[cfg(test)]
mod tests {
    use tau_protocol::Plugin;
    use tau_sdk::Runtime;

    use super::*;

    #[test]
    fn a_question_is_asked_answered_and_kept() {
        let mut ask = Runtime::<Ask>::default();
        ask.handle(Event::Opened { saved: None }, 0);
        let out = ask.handle(Event::Entered { field: "ask".into(), text: "why?".into(), when: tau_protocol::When::Next }, 1);
        assert!(out.contains(&Effect::Agent(0, Command::Run("why?".into()))));
        assert!(out.contains(&Effect::Describe("Ask: why?".into())));
        ask.handle(Event::Agent(0, Heard::Text("Because.".into())), 2);
        let out = ask.handle(Event::Agent(0, Heard::Done { left: vec![] }), 3);
        assert!(out.contains(&Effect::YourTurn));
        let saved = ask.save().unwrap();
        let mut again = Runtime::<Ask>::default();
        again.handle(Event::Opened { saved: Some(saved) }, 4);
        assert_eq!(again.model().unwrap().said, [("why?".to_string(), "Because.".to_string())]);
    }
}

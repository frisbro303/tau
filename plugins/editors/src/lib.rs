//! Editors: the files a session's agent opens, each in a sezai of its own, shown in the window
//! as a session of its own. It offers its owner's agent the tool that opens one, and gives
//! each the file, and the models; closing one, it's gone.

#[cfg(target_arch = "wasm32")]
mod guest;

use std::collections::VecDeque;

use serde_json::{Value, json};
use tau_protocol::{Effect, Event, Grant, Message, Peer, Plugin, Target, Tool};

/// The tool that opens a file in an editor.
pub const OPEN_EDITOR: &str = "open_editor";

fn open_editor() -> Tool {
    Tool {
        name: OPEN_EDITOR.into(),
        description: "Open a file in an editor, a session of its own the user goes to with ⌥Tab, to read and write: a Typst \
                      document, say. What they type is saved to the file as they go, so read it again before you change it. Your own \
                      edits to it show up in the editor."
            .into(),
        schema: json!({
            "type": "object",
            "properties": { "path": { "type": "string", "description": "The file's full path. It's made if it isn't there." } },
            "required": ["path"],
        })
        .to_string(),
    }
}

#[derive(Default)]
pub struct Editors {
    /// Those it owns, and their files; and the files of those it's starting, in order.
    open: Vec<(u64, String)>,
    starting: VecDeque<String>,
}

impl Plugin for Editors {
    fn name(&self) -> &str {
        "editors"
    }

    fn save(&self) -> Option<String> {
        Some(json!(self.open).to_string())
    }

    fn handle(&mut self, event: Event, _now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                self.open = saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
                out.push(owner(Message::Offer(open_editor())));
            }
            Event::Message { from: Peer::Owner, body: Message::Call { call, name, input } } if name == OPEN_EDITOR => {
                let result = self.open_file(&input, &mut out);
                out.push(owner(Message::Answer { call, result }));
            }
            Event::Message { from: Peer::Child(key), body: Message::Close } => out.push(Effect::CloseSession(key)),
            Event::Started(key) => {
                if let Some(path) = self.starting.pop_front() {
                    out.extend([
                        Effect::Grant { to: key, grant: Grant::Files(path.clone()) },
                        Effect::Grant { to: key, grant: Grant::Models },
                        Effect::Send { to: Peer::Child(key), body: Message::Open(path.clone()) },
                        Effect::Present(key),
                        Effect::Save,
                    ]);
                    self.open.push((key, path));
                }
            }
            Event::Ended(key) => {
                self.open.retain(|(editor, _)| *editor != key);
                out.push(Effect::Save);
            }
            _ => {}
        }
        out
    }
}

fn owner(body: Message) -> Effect {
    Effect::Send { to: Peer::Owner, body }
}

impl Editors {
    fn open_file(&mut self, input: &str, out: &mut Vec<Effect>) -> Result<String, String> {
        let input: Value = serde_json::from_str(input).unwrap_or_default();
        let Some(path) = input["path"].as_str().filter(|path| path.starts_with('/')) else {
            return Err("`path` is to be a full path.".into());
        };
        if self.open.iter().any(|(_, open)| open == path) || self.starting.iter().any(|starting| starting == path) {
            return Ok(format!("{path} was open already, in an editor session of its own: the user goes to it with ⌥Tab."));
        }
        self.starting.push_back(path.into());
        out.push(Effect::Start(Target::New("sezai".into())));
        Ok(format!("{path} is open in an editor session of its own: the user goes to it with ⌥Tab."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(editors: &mut Editors, path: &str) -> Vec<Effect> {
        let body = Message::Call { call: "c".into(), name: OPEN_EDITOR.into(), input: json!({ "path": path }).to_string() };
        editors.handle(Event::Message { from: Peer::Owner, body }, 0)
    }

    fn answer(effects: &[Effect]) -> Result<String, String> {
        effects.iter().find_map(|e| if let Effect::Send { body: Message::Answer { result, .. }, .. } = e { Some(result.clone()) } else { None }).unwrap()
    }

    #[test]
    fn it_offers_the_tool_and_opens_a_file_in_a_sezai_of_its_own() {
        let mut editors = Editors::default();
        assert_eq!(editors.handle(Event::Opened { saved: None }, 0), [owner(Message::Offer(open_editor()))]);
        assert!(answer(&call(&mut editors, "notes.typ")).is_err());
        let opened = call(&mut editors, "/d/a.typ");
        assert!(opened.contains(&Effect::Start(Target::New("sezai".into()))));
        assert!(answer(&opened).is_ok());
        let started = editors.handle(Event::Started(3), 0);
        for asked in [
            Effect::Grant { to: 3, grant: Grant::Files("/d/a.typ".into()) },
            Effect::Grant { to: 3, grant: Grant::Models },
            Effect::Send { to: Peer::Child(3), body: Message::Open("/d/a.typ".into()) },
            Effect::Present(3),
        ] {
            assert!(started.contains(&asked), "{asked:?}");
        }
        let again = call(&mut editors, "/d/a.typ");
        assert!(!again.iter().any(|e| matches!(e, Effect::Start(_))));
        assert!(answer(&again).unwrap().contains("was open already"));
        let mut restored = Editors::default();
        restored.handle(Event::Opened { saved: editors.save() }, 0);
        assert!(answer(&call(&mut restored, "/d/a.typ")).unwrap().contains("was open already"));
        assert!(editors.handle(Event::Message { from: Peer::Child(3), body: Message::Close }, 0).contains(&Effect::CloseSession(3)));
        editors.handle(Event::Ended(3), 0);
        assert!(call(&mut editors, "/d/a.typ").contains(&Effect::Start(Target::New("sezai".into()))), "closed, it's opened anew");
    }
}

use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Tutor;

wit_bindgen::generate!({ path: "../../../wit", world: "skilled-commanding-session" });

thread_local! {
    static PLUGIN: RefCell<Tutor> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        PLUGIN.with_borrow(|plugin| plugin.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let effects = match serde_json::from_str(&event) {
            Ok(event) => PLUGIN.with_borrow_mut(|plugin| plugin.handle(event, now)),
            Err(_) => vec![],
        };
        serde_json::to_string(&effects).unwrap_or_else(|_| "[]".into())
    }

    fn save() -> Option<String> {
        PLUGIN.with_borrow(|plugin| plugin.save())
    }

    fn protocol() -> String {
        tau_protocol::PROTOCOL.into()
    }

    fn skills() -> Vec<Skill> {
        vec![Skill { name: crate::guide::NAME.into(), description: crate::guide::DESCRIPTION.into(), text: crate::guide::GUIDE.into() }]
    }

    fn commands() -> Vec<Command> {
        vec![Command { id: "tutor".into(), name: "Tutor".into(), about: "your courses".into(), keys: Some(crate::SHORTCUT.into()) }]
    }

    fn command(_id: String, sessions: String) -> String {
        let sessions: Vec<tau_protocol::Listed> = serde_json::from_str(&sessions).unwrap_or_default();
        let target = sessions.into_iter().next().map_or(tau_protocol::Target::New("tutor".into()), |listed| listed.target);
        serde_json::to_string(&[tau_protocol::Message::Go(target)]).unwrap_or_else(|_| "[]".into())
    }
}

export!(Exported);

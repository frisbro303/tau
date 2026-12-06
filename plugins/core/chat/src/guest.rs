use std::cell::RefCell;

use tau_protocol::Plugin as _;

use tau_sdk::Runtime;

use crate::Chat;

wit_bindgen::generate!({ path: "../../../wit", world: "commanding-session" });

thread_local! {
    static CHAT: RefCell<Runtime<Chat>> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        CHAT.with_borrow(|chat| chat.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let Ok(event) = serde_json::from_str(&event) else { return "[]".into() };
        let effects = CHAT.with_borrow_mut(|chat| chat.handle(event, now));
        serde_json::to_string(&effects).expect("effects are plain data")
    }

    fn save() -> Option<String> {
        CHAT.with_borrow(|chat| chat.save())
    }

    fn protocol() -> String {
        tau_protocol::PROTOCOL.into()
    }

    fn commands() -> Vec<Command> {
        vec![Command { id: "new".into(), name: "New chat".into(), about: "a new session".into(), keys: None }]
    }

    fn command(_id: String, _sessions: String) -> String {
        serde_json::to_string(&[tau_protocol::Message::Go(tau_protocol::Target::New("chat".into()))]).unwrap_or_else(|_| "[]".into())
    }
}

export!(Exported);

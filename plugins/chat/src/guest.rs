use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Chat;

wit_bindgen::generate!({ path: "../../wit", world: "session" });

thread_local! {
    static CHAT: RefCell<Chat> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        CHAT.with_borrow(|chat| chat.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let event = serde_json::from_str(&event).expect("tau sends events it can read");
        let effects = CHAT.with_borrow_mut(|chat| chat.handle(event, now));
        serde_json::to_string(&effects).expect("effects are plain data")
    }

    fn suggestions(typed: String) -> String {
        let suggestions = CHAT.with_borrow(|chat| chat.suggestions(&typed));
        serde_json::to_string(&suggestions).expect("suggestions are plain data")
    }

    fn save() -> Option<String> {
        CHAT.with_borrow(|chat| chat.save())
    }
}

export!(Exported);

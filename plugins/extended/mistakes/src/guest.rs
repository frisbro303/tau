use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Mistakes;

wit_bindgen::generate!({ path: "../../../wit", world: "session" });

thread_local! {
    static MISTAKES: RefCell<Mistakes> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        MISTAKES.with_borrow(|mistakes| mistakes.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let effects = match serde_json::from_str(&event) {
            Ok(event) => MISTAKES.with_borrow_mut(|mistakes| mistakes.handle(event, now)),
            Err(_) => vec![],
        };
        serde_json::to_string(&effects).unwrap_or_else(|_| "[]".into())
    }

    fn save() -> Option<String> {
        MISTAKES.with_borrow(|mistakes| mistakes.save())
    }

    fn protocol() -> String {
        tau_protocol::PROTOCOL.into()
    }
}

export!(Exported);

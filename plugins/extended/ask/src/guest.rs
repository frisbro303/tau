use std::cell::RefCell;

use tau_protocol::Plugin as _;
use tau_sdk::Runtime;

use crate::Ask;

wit_bindgen::generate!({ path: "../../../wit", world: "session" });

thread_local! {
    static ASK: RefCell<Runtime<Ask>> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        "ask".into()
    }

    fn handle(event: String, now: u64) -> String {
        let effects = match serde_json::from_str(&event) {
            Ok(event) => ASK.with_borrow_mut(|ask| ask.handle(event, now)),
            Err(_) => vec![],
        };
        serde_json::to_string(&effects).unwrap_or_else(|_| "[]".into())
    }

    fn save() -> Option<String> {
        ASK.with_borrow(|ask| ask.save())
    }

    fn protocol() -> String {
        tau_protocol::PROTOCOL.into()
    }
}

export!(Exported);

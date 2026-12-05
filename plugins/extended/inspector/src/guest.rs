use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Inspector;

wit_bindgen::generate!({ path: "../../../wit", world: "session" });

thread_local! {
    static PLUGIN: RefCell<Inspector> = RefCell::default();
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
}

export!(Exported);

use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Calendar;

wit_bindgen::generate!({ path: "../../../wit", world: "skilled-session" });

thread_local! {
    static PLUGIN: RefCell<Calendar> = RefCell::default();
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
}

export!(Exported);

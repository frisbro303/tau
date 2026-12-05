use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Sezai;

wit_bindgen::generate!({ path: "../../../wit", world: "opening-session" });

thread_local! {
    static SEZAI: RefCell<Sezai> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        SEZAI.with_borrow(|sezai| sezai.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let event = serde_json::from_str(&event).expect("tau sends events it can read");
        let effects = SEZAI.with_borrow_mut(|sezai| sezai.handle(event, now));
        serde_json::to_string(&effects).expect("effects are plain data")
    }

    fn save() -> Option<String> {
        SEZAI.with_borrow(|sezai| sezai.save())
    }

    fn protocol() -> String {
        tau_protocol::PROTOCOL.into()
    }

    fn openers() -> Vec<Opener> {
        let tool = crate::opener();
        vec![Opener { name: tool.name, description: tool.description, input_schema: tool.schema, file: Some("path".into()), models: true }]
    }
}

export!(Exported);

use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Write;

wit_bindgen::generate!({ path: "../../wit", world: "session" });

thread_local! {
    static WRITE: RefCell<Write> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        WRITE.with_borrow(|write| write.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let event = serde_json::from_str(&event).expect("tau sends events it can read");
        let effects = WRITE.with_borrow_mut(|write| write.handle(event, now));
        serde_json::to_string(&effects).expect("effects are plain data")
    }

    fn save() -> Option<String> {
        WRITE.with_borrow(|write| write.save())
    }

    fn pixels(canvas: String) -> Vec<u8> {
        WRITE.with_borrow_mut(|write| write.pixels(&canvas))
    }
}

export!(Exported);

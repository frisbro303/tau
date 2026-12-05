use std::cell::RefCell;

use tau_protocol::Plugin as _;

use crate::Wgw;

wit_bindgen::generate!({ path: "../../wit", world: "session" });

thread_local! {
    static WGW: RefCell<Wgw> = RefCell::default();
}

struct Exported;

impl Guest for Exported {
    fn name() -> String {
        WGW.with_borrow(|wgw| wgw.name().to_string())
    }

    fn handle(event: String, now: u64) -> String {
        let event = serde_json::from_str(&event).expect("tau sends events it can read");
        let effects = WGW.with_borrow_mut(|wgw| wgw.handle(event, now));
        serde_json::to_string(&effects).expect("effects are plain data")
    }

    fn save() -> Option<String> {
        WGW.with_borrow(|wgw| wgw.save())
    }

    fn pixels(canvas: String) -> Vec<u8> {
        WGW.with_borrow_mut(|wgw| wgw.pixels(&canvas))
    }
}

export!(Exported);

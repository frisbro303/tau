use serde_json::Value;
use tau_protocol::{Flags, Plugin};

#[test]
fn every_saved_chat_opens_as_it_was() {
    let Ok(dir) = std::env::var("SAVES") else { return };
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(session) = serde_json::from_str::<Value>(&text) else { continue };
        if session["plugin"] != "chat" || session["saved"].is_null() {
            continue;
        }
        let saved = session["saved"].clone();
        let before = saved["items"].as_array().map_or(0, Vec::len);
        let mut chat = tau_sdk::Runtime::<chat::Chat>::default();
        let step = chat.init(Flags { saved: Some(saved.clone()), ..Flags::default() }, 0);
        let shown = step.view.map_or(0, |view| view.blocks.len());
        if let Some(again) = chat.save() {
            assert_eq!(again["items"].as_array().map_or(0, Vec::len), shown, "{}", path.display());
            assert_eq!(again, saved, "{}: saved as it was", path.display());
        }
        assert_eq!(shown, before, "{}: every item shown", path.display());
        checked += 1;
    }
    println!("checked {checked} saved chats");
    assert!(checked > 0);
}

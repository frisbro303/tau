use serde_json::Value;
use tau_protocol::{Effect, Event, Open, Plugin, Target};

#[test]
fn every_saved_chat_opens_as_it_was() {
    let Ok(dir) = std::env::var("SAVES") else { return };
    let mut checked = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let Ok(mut saved) = serde_json::from_str::<Value>(&text) else { continue };
        if saved["plugin"] != "chat" {
            continue;
        }
        let owned: Vec<Open> = saved["children"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|child| {
                let id = child["session"].as_u64()?;
                let child_file: Value = serde_json::from_str(&std::fs::read_to_string(std::path::Path::new(&dir).join(format!("{id}.json"))).ok()?).ok()?;
                Some(Open { key: child["key"].as_u64()?, plugin: child_file["plugin"].as_str()?.into(), ..Open::default() })
            })
            .collect();
        let fields = saved.as_object_mut().unwrap();
        for ours in ["plugin", "description", "agent", "granted", "grants", "owned", "listed", "next", "children"] {
            fields.remove(ours);
        }
        for item in saved["items"].as_array_mut().into_iter().flatten() {
            if item.get("tool").is_some() && item["took_ms"].is_null() {
                item["took_ms"] = 0.into();
            }
        }
        let before = saved["items"].as_array().map_or(0, Vec::len);
        let mut chat = tau_sdk::Runtime::<chat::Chat>::default();
        chat.handle(Event::Open(owned.clone()), 0);
        let out = chat.handle(Event::Opened { saved: Some(saved.to_string()) }, 0);
        let shown = out.iter().filter(|e| matches!(e, Effect::Show { .. })).count();
        assert!(!out.iter().any(|e| matches!(e, Effect::Start(Target::New(plugin)) if plugin == "agent")), "{}: its agent is its own", path.display());
        for agent in owned.iter().filter(|o| o.plugin == "agent" && saved["tau-sdk-children"]["agent"] == o.key) {
            assert!(out.contains(&Effect::CloseSession(agent.key)), "{}: the agent it had is let go", path.display());
        }
        if let Some(again) = chat.save() {
            let again: Value = serde_json::from_str(&again).unwrap();
            assert_eq!(again["items"].as_array().map_or(0, Vec::len), shown, "{}", path.display());
            assert_eq!(again["items"], saved["items"], "{}: saved as it was", path.display());
        }
        assert_eq!(shown, before, "{}: every item shown", path.display());
        checked += 1;
    }
    println!("checked {checked} saved chats");
    assert!(checked > 0);
}

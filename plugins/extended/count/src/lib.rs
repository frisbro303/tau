//! `count`: the lines, words and bytes of a text, as `wc` has them.
//!
//! A plugin's tools and what they do, against `wit/plugin.wit`, with a skill for the model (the
//! `skilled` world; `plugin` is the same with none). It can reach nothing: it works on what it's
//! given.

wit_bindgen::generate!({ path: "../../../wit", world: "skilled" });

use serde_json::Value;

struct Count;

impl Guest for Count {
    fn tools() -> Vec<Tool> {
        vec![Tool {
            // The plugin's own name: the model sees it as `count`, not `count_count`.
            name: "count".into(),
            description: "Count the lines, words and bytes of a text.".into(),
            input_schema: r#"{
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }"#
            .into(),
        }]
    }

    fn skills() -> Vec<Skill> {
        vec![Skill {
            name: "counting".into(),
            description: "When the user asks how long a text or file is.".into(),
            text: "Use count; for a file, read it first and count what it says.".into(),
        }]
    }

    fn call(_name: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let text = input["text"].as_str().ok_or("missing `text`")?;
        Ok(format!("{} lines, {} words, {} bytes", text.lines().count(), text.split_whitespace().count(), text.len()))
    }
}

export!(Count);

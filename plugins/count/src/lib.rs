//! `count`: the lines, words and bytes of files in the project, as `wc` has them.
//!
//! A plugin's tools and what they do, against `wit/plugin.wit`. It sees the project's
//! folder (read-only) through `std::fs`, at relative paths or its own absolute one.

wit_bindgen::generate!({ path: "../../wit", world: "plugin" });

use serde_json::Value;

struct Count;

impl Guest for Count {
    fn tools() -> Vec<Tool> {
        vec![Tool {
            // The plugin's own name: the model sees it as `count`, not `count_count`.
            name: "count".into(),
            description: "Count the lines, words and bytes of files in the project.".into(),
            input_schema: r#"{
                "type": "object",
                "properties": { "paths": { "type": "array", "items": { "type": "string" } } },
                "required": ["paths"]
            }"#
            .into(),
        }]
    }

    fn call(_name: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        let paths = input["paths"].as_array().ok_or("missing `paths`")?;
        let mut out = String::new();
        for path in paths.iter().filter_map(Value::as_str) {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    out += &format!("{:>8} {:>8} {:>8} {path}\n", text.lines().count(), text.split_whitespace().count(), bytes.len());
                }
                Err(e) => out += &format!("{path}: {e}\n"),
            }
        }
        Ok(out)
    }
}

export!(Count);

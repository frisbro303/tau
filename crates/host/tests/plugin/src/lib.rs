//! The tests' plugin: `echo` says back its input; `spin` never ends; `fail` panics.

wit_bindgen::generate!({ path: "../../../../wit", world: "plugin" });

use serde_json::Value;

struct Probe;

fn tool(name: &str, description: &str, schema: &str) -> Tool {
    Tool { name: name.into(), description: description.into(), input_schema: schema.into() }
}

impl Guest for Probe {
    fn tools() -> Vec<Tool> {
        vec![
            tool("echo", "Say the input back.", r#"{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}"#),
            tool("spin", "Never end.", r#"{"type":"object"}"#),
            tool("fail", "Panic.", r#"{"type":"object"}"#),
        ]
    }

    fn call(name: String, input: String) -> Result<String, String> {
        let input: Value = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        match name.as_str() {
            "echo" => Ok(input["text"].as_str().unwrap_or_default().to_string()),
            "spin" => {
                let mut n: u64 = 0;
                loop {
                    n = std::hint::black_box(n.wrapping_add(1));
                }
            }
            "fail" => panic!("the probe was asked to fail"),
            _ => Err(format!("no tool {name}")),
        }
    }
}

export!(Probe);

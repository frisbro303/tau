use std::path::PathBuf;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

pub fn dir() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau"))
}

pub fn file(name: &str) -> Option<PathBuf> {
    dir().map(|dir| dir.join(name))
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub zoom: Option<f32>,
    pub providers: Vec<Provider>,
    pub remote: Option<Remote>,
    pub dictation: Dictation,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Provider {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub key_env: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Remote {
    #[serde(default)]
    pub ssh: String,
    #[serde(default)]
    pub forward: Vec<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Dictation {
    pub model: Option<String>,
    pub key: Option<String>,
    pub verbatim_key: Option<String>,
    pub language: Option<String>,
    pub whisper: Option<String>,
    pub whisper_url: Option<String>,
}

pub fn settings() -> Settings {
    let raw = raw();
    Settings {
        zoom: raw.get("zoom").and_then(Value::as_f64).map(|zoom| zoom as f32),
        providers: raw.get("providers").and_then(Value::as_array).into_iter().flatten().filter_map(|entry| read(entry)).collect(),
        remote: raw.get("remote").and_then(read::<Remote>).filter(|remote| !remote.ssh.trim().is_empty()),
        dictation: raw.get("dictation").and_then(read).unwrap_or_default(),
    }
}

pub fn change(edit: impl FnOnce(&mut Map<String, Value>)) {
    let Some(path) = file("settings.json") else { return };
    let mut raw = raw();
    edit(&mut raw);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    std::fs::write(&path, serde_json::to_string_pretty(&raw).unwrap_or_default()).ok();
}

fn raw() -> Map<String, Value> {
    let text = file("settings.json").and_then(|path| std::fs::read_to_string(path).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn read<T: DeserializeOwned>(value: &Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_section_leaves_the_others() {
        let raw: Value = serde_json::json!({ "providers": [{ "name": "box", "url": "http://x" }, { "url": 3 }], "dictation": { "key": "ctrl-space" } });
        let providers: Vec<Provider> = raw["providers"].as_array().unwrap().iter().filter_map(read).collect();
        assert_eq!(providers.len(), 1);
        assert_eq!(read::<Dictation>(&raw["dictation"]).unwrap().key.as_deref(), Some("ctrl-space"));
        assert!(read::<Remote>(&serde_json::json!({ "forward": [8080, "8178"] })).is_some_and(|remote| remote.ssh.is_empty()));
    }
}

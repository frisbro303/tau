use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

pub fn dir() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau"))
}

pub fn file(name: &str) -> Option<PathBuf> {
    dir().map(|dir| dir.join(name))
}

pub fn home(path: &str) -> PathBuf {
    let home = std::env::home_dir();
    match (path, path.strip_prefix("~/"), home) {
        ("~", _, Some(home)) => home,
        (_, Some(rest), Some(home)) => home.join(rest),
        _ => path.into(),
    }
}

pub fn keep(path: &Path, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension(format!("{}.partial", std::process::id()));
    std::fs::write(&partial, bytes).and_then(|()| std::fs::rename(&partial, path)).inspect_err(|_| drop(std::fs::remove_file(&partial)))
}

/// What `~/.tau/settings.json` says. Each part is read on its own: one that can't be read
/// leaves the others.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    pub zoom: Option<f32>,
    pub providers: Vec<Provider>,
    pub remote: Option<Remote>,
    pub completion: Completion,
}

/// The editor's suggestions as code is typed: `model`, the model that writes them (`off`, none).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Completion {
    #[serde(default)]
    pub model: Option<String>,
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
    pub forward: Vec<Forward>,
}

/// A port forwarded: the same port there, or `local:remote`, or `local:host:remote`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Forward {
    Port(u16),
    Spec(String),
}

pub fn settings() -> Settings {
    let raw = raw();
    Settings {
        zoom: raw.get("zoom").and_then(Value::as_f64).map(|zoom| zoom as f32),
        providers: raw.get("providers").and_then(Value::as_array).into_iter().flatten().filter_map(read).collect(),
        remote: raw.get("remote").and_then(read::<Remote>).filter(|remote| !remote.ssh.trim().is_empty()),
        completion: raw.get("completion").and_then(read).unwrap_or_default(),
    }
}

/// Keep `zoom` as the zoom, to two places; what else is there stays as it's written.
pub fn set_zoom(zoom: f32) {
    change(|all| drop(all.insert("zoom".into(), serde_json::json!((zoom as f64 * 100.).round() / 100.))));
}

fn change(edit: impl FnOnce(&mut Map<String, Value>)) {
    let Some(path) = file("settings.json") else { return };
    let mut raw = raw();
    edit(&mut raw);
    keep(&path, serde_json::to_string_pretty(&raw).unwrap_or_default()).ok();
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
        let raw: Value = serde_json::json!({ "providers": [{ "name": "box", "url": "http://x" }, { "url": 3 }] });
        let providers: Vec<Provider> = raw["providers"].as_array().unwrap().iter().filter_map(read).collect();
        assert_eq!(providers.len(), 1);
        let remote = read::<Remote>(&serde_json::json!({ "forward": [8080, "8178"] })).unwrap();
        assert_eq!((remote.ssh.as_str(), remote.forward), ("", vec![Forward::Port(8080), Forward::Spec("8178".into())]));
    }

    #[test]
    fn home_is_the_tilde_and_kept_files_are_whole() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(
            (super::home("~"), super::home("~/a/b"), super::home("/x/~/y"), super::home("~x")),
            (home.clone(), home.join("a/b"), "/x/~/y".into(), "~x".into())
        );
        let dir = std::env::temp_dir().join(format!("tau-keep-{}", std::process::id()));
        let file = dir.join("deep/settings.json");
        keep(&file, "one").unwrap();
        keep(&file, "two").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1, "nothing partial left");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

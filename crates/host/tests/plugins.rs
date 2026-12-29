//! Plugins, read and called: the probe (`tests/probe`), built for wasm32-unknown-unknown.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use tau_host::plugins::Available;
use tau_host::plugins::{self, Loaded};

fn probe() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/probe");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "--quiet", "--target", "wasm32-unknown-unknown"])
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .expect("cargo runs");
    assert!(built.success(), "the probe didn't build: is wasm32-unknown-unknown there? (rustup target add wasm32-unknown-unknown)");
    dir.join("target/wasm32-unknown-unknown/release/probe.wasm")
}

/// A plugins folder with the probe in it, allowed to run.
fn setup(name: &str) -> (PathBuf, Available) {
    let dir = std::env::temp_dir().join(format!("tau-plugins-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("probe.wasm");
    std::fs::copy(probe(), &file).unwrap();
    let (found, problems) = plugins::found(&dir);
    assert!(problems.is_empty(), "{problems:?}");
    let plugin = found.into_iter().next().unwrap();
    (dir, Available { name: "chat".into(), ..plugin })
}

fn load(plugin: &Available) -> Loaded {
    let loaded = plugins::load(std::slice::from_ref(plugin), plugins::NATIVE);
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded
}

fn nothing(_: &str, _: serde_json::Value) -> Result<serde_json::Value, String> {
    Err("not used".into())
}

fn call(loaded: &Loaded, command: &str, input: serde_json::Value) -> (Result<serde_json::Value, String>, Vec<plugins::Start>) {
    loaded.commands.iter().find(|c| c.own == command).unwrap().call(&input, &AtomicBool::new(false), &nothing, &|_| {})
}

#[test]
fn commands_and_skills_are_named_for_their_plugin_and_used() {
    let (_, plugin) = setup("call");
    let loaded = load(&plugin);
    let names: Vec<&str> = loaded.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["chat.echo", "chat.spin", "chat.fail", "chat.open"]);
    assert_eq!(loaded.commands[0].schema["required"], json!(["text"]));
    assert_eq!(loaded.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["probing"]);
    assert_eq!(call(&loaded, "echo", json!({ "text": "hello" })), (Ok(json!("hello")), vec![]));
    assert_eq!(call(&loaded, "open", json!({ "path": "/a" })), (Ok(json!("opened")), vec![("probe".into(), json!({ "path": "/a" }))]));
}

#[test]
fn a_spinning_call_is_stopped_when_the_user_stops() {
    let (_, plugin) = setup("spin");
    let loaded = load(&plugin);
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let (said, _) = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::SeqCst);
        });
        loaded.commands.iter().find(|c| c.own == "spin").unwrap().call(&json!({}), &cancel, &nothing, &|_| {})
    });
    assert_eq!(said, Err("stopped by the user".into()));
    assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
}

#[test]
fn a_panic_is_an_error() {
    let (_, plugin) = setup("fail");
    let error = call(&load(&plugin), "fail", json!({})).0.unwrap_err();
    assert!(error.starts_with("it crashed"), "{error}");
}

#[test]
fn what_isnt_a_plugin_is_a_problem_not_a_failure() {
    let (dir, _) = setup("broken");
    std::fs::write(dir.join("broken.wasm"), b"not wasm").unwrap();
    // A module importing a function of WASI's.
    std::fs::write(dir.join("wanting.wasm"), b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x02\x0d\x01\x04wasi\x04exit\0\0").unwrap();
    let (found, problems) = plugins::found(&dir);
    assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["probe"]);
    assert!(problems.len() == 2 && problems[0].contains("broken.wasm") && problems[1].contains("wanting.wasm"), "{problems:?}");
}

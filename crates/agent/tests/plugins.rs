//! Plugins, loaded and called: the probe (`tests/plugin`), built for
//! wasm32-unknown-unknown.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use tau_agent::plugins::{self, Loaded};

/// The probe, built (Cargo has it cached after the first time).
fn probe() -> PathBuf {
    built(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plugin"), "probe")
}

fn built(dir: &Path, name: &str) -> PathBuf {
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "--quiet", "--target", "wasm32-unknown-unknown"])
        .current_dir(dir)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .expect("cargo runs");
    assert!(built.success(), "{name} didn't build: is wasm32-unknown-unknown there? (rustup target add wasm32-unknown-unknown)");
    dir.join(format!("target/wasm32-unknown-unknown/release/{name}.wasm"))
}

/// A plugins folder with the probe in it.
fn setup(name: &str) -> PathBuf {
    let plugins = std::env::temp_dir().join(format!("tau-plugins-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&plugins);
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::copy(probe(), plugins.join("probe.wasm")).unwrap();
    plugins
}

fn load(plugins: &Path) -> Loaded {
    let loaded = plugins::load(&[plugins.to_path_buf()]);
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded
}

fn call(loaded: &Loaded, tool: &str, input: serde_json::Value) -> Result<String, String> {
    loaded.plugins[0].call(tool, &input, &AtomicBool::new(false))
}

#[test]
fn tools_are_named_for_their_plugin_and_called() {
    let plugins = setup("call");
    let loaded = load(&plugins);
    let names: Vec<&str> = loaded.plugins[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["probe_echo", "probe_spin", "probe_fail"]);
    assert_eq!(loaded.plugins[0].tools[0].schema["required"], json!(["text"]));
    assert_eq!(call(&loaded, "echo", json!({ "text": "hello" })), Ok("hello".into()));
}

#[test]
fn a_spinning_plugin_is_stopped_when_the_user_stops() {
    let plugins = setup("spin");
    let loaded = load(&plugins);
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::SeqCst);
        });
        loaded.plugins[0].call("spin", &json!({}), &cancel)
    });
    assert_eq!(result, Err("stopped by the user".into()));
    assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
}

#[test]
fn a_panic_is_an_error() {
    let plugins = setup("fail");
    let loaded = load(&plugins);
    let error = call(&loaded, "fail", json!({})).unwrap_err();
    assert!(error.starts_with("it crashed"), "{error}");
}

#[test]
fn what_isnt_a_plugin_is_a_problem_not_a_failure() {
    let plugins = setup("broken");
    std::fs::write(plugins.join("broken.wasm"), b"not wasm").unwrap();
    let loaded = plugins::load(&[plugins]);
    assert_eq!(loaded.plugins.len(), 1);
    assert_eq!(loaded.problems.len(), 1);
    assert!(loaded.problems[0].contains("broken.wasm"), "{}", loaded.problems[0]);
}

#[test]
fn a_plugin_wanting_more_than_our_interface_isnt_loaded() {
    let plugins = setup("wanting");
    // A module importing a function of WASI's.
    let wanting = b"\0asm\x01\0\0\0\x01\x04\x01\x60\0\0\x02\x0d\x01\x04wasi\x04exit\0\0";
    std::fs::write(plugins.join("wanting.wasm"), wanting).unwrap();
    let loaded = plugins::load(&[plugins]);
    assert_eq!(loaded.plugins.len(), 1, "the probe");
    assert!(loaded.problems[0].contains("wanting.wasm"), "{}", loaded.problems[0]);
}

#[test]
fn any_plugin_may_register_skills() {
    let plugins = setup("skills");
    std::fs::copy(built(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/extended/learn"), "learn"), plugins.join("learn.wasm")).unwrap();
    std::fs::copy(built(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/extended/count"), "count"), plugins.join("count.wasm")).unwrap();
    let loaded = load(&plugins);
    assert_eq!(loaded.sessions.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["learn"], "it's a session plugin all the same");
    assert_eq!(loaded.plugins.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["count", "probe"]);
    let names: Vec<&str> = loaded.skills.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["counting", "learn-courses"], "and the probe has none");
    assert!(loaded.skills[1].text.contains("course.json"));
}

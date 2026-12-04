//! Plugins, loaded and called: the probe (`tests/plugin`), built for wasm32-wasip2,
//! in a project of its own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;
use tau_agent::plugins::{self, Grants, Loaded};

/// The probe, built (Cargo has it cached after the first time).
fn probe() -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/plugin");
    let built = Command::new(env!("CARGO"))
        .args(["build", "--release", "--quiet", "--target", "wasm32-wasip2"])
        .current_dir(&dir)
        .env_remove("CARGO_TARGET_DIR")
        .status()
        .expect("cargo runs");
    assert!(built.success(), "the probe didn't build: is wasm32-wasip2 there? (rustup target add wasm32-wasip2)");
    dir.join("target/wasm32-wasip2/release/probe.wasm")
}

/// A project with `a.txt` in it, and a plugins folder with the probe in it.
fn project(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("tau-plugins-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (project, plugins) = (root.join("project"), root.join("plugins"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&plugins).unwrap();
    std::fs::write(project.join("a.txt"), "alpha").unwrap();
    std::fs::copy(probe(), plugins.join("probe.wasm")).unwrap();
    (project.canonicalize().unwrap(), plugins)
}

fn load(project: &Path, plugins: &Path, grants: Grants) -> Loaded {
    let loaded = plugins::load(&[plugins.to_path_buf()], project, &HashMap::from([("probe".to_string(), grants)]));
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded
}

fn call(loaded: &Loaded, project: &Path, tool: &str, input: serde_json::Value) -> Result<String, String> {
    let plugin = &loaded.plugins[0];
    plugin.call(tool, &input, project, &AtomicBool::new(false))
}

#[test]
fn tools_are_named_for_their_plugin_and_called() {
    let (project, plugins) = project("call");
    let loaded = load(&project, &plugins, Grants::default());
    let names: Vec<&str> = loaded.plugins[0].tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["probe_echo", "probe_read", "probe_write", "probe_spin", "probe_fail"]);
    assert_eq!(loaded.plugins[0].tools[1].schema["required"], json!(["path"]));
    assert_eq!(call(&loaded, &project, "echo", json!({ "text": "hello" })), Ok("hello".into()));
}

#[test]
fn the_project_is_readable_by_relative_and_absolute_path_and_nothing_else_is() {
    let (project, plugins) = project("read");
    let loaded = load(&project, &plugins, Grants::default());
    assert_eq!(call(&loaded, &project, "read", json!({ "path": "a.txt" })), Ok("alpha".into()));
    let absolute = project.join("a.txt");
    assert_eq!(call(&loaded, &project, "read", json!({ "path": absolute })), Ok("alpha".into()));
    assert!(call(&loaded, &project, "read", json!({ "path": "/etc/hosts" })).is_err());
    assert!(call(&loaded, &project, "read", json!({ "path": "../plugins/probe.wasm" })).is_err());
}

#[test]
fn writing_wants_a_grant() {
    let (project, plugins) = project("write");
    let loaded = load(&project, &plugins, Grants::default());
    assert!(call(&loaded, &project, "write", json!({ "path": "b.txt" })).is_err());
    assert!(!project.join("b.txt").exists());

    let loaded = load(&project, &plugins, Grants { write: true, ..Grants::default() });
    assert_eq!(call(&loaded, &project, "write", json!({ "path": "b.txt" })), Ok("written".into()));
    assert_eq!(std::fs::read_to_string(project.join("b.txt")).unwrap(), "hi");
}

#[test]
fn a_spinning_plugin_is_stopped_when_the_user_stops() {
    let (project, plugins) = project("spin");
    let loaded = load(&project, &plugins, Grants::default());
    let cancel = AtomicBool::new(false);
    let start = Instant::now();
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(300));
            cancel.store(true, Ordering::SeqCst);
        });
        loaded.plugins[0].call("spin", &json!({}), &project, &cancel)
    });
    assert_eq!(result, Err("stopped by the user".into()));
    assert!(start.elapsed() < Duration::from_secs(2), "took {:?}", start.elapsed());
}

#[test]
fn a_panic_is_an_error_saying_why() {
    let (project, plugins) = project("fail");
    let loaded = load(&project, &plugins, Grants::default());
    let error = call(&loaded, &project, "fail", json!({})).unwrap_err();
    assert!(error.contains("the probe was asked to fail"), "{error}");
}

#[test]
fn what_isnt_a_plugin_is_a_problem_not_a_failure() {
    let (project, plugins) = project("broken");
    std::fs::write(plugins.join("broken.wasm"), b"not wasm").unwrap();
    let loaded = plugins::load(&[plugins], &project, &HashMap::new());
    assert_eq!(loaded.plugins.len(), 1);
    assert_eq!(loaded.problems.len(), 1);
    assert!(loaded.problems[0].contains("broken.wasm"), "{}", loaded.problems[0]);
}

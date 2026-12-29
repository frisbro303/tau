//! Plugins, read and used: the probe (`tests/probe`), built for wasm32-unknown-unknown.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;
use tau_host::plugins::Available;
use tau_host::plugins::{self, Loaded};
use tau_protocol::{Cmd, Flags, Msg, Part, Plugin};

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
    let loaded = plugins::load(std::slice::from_ref(plugin), tau_host::bundled::NAMES);
    assert_eq!(loaded.problems, Vec::<String>::new());
    loaded
}

/// What its instance asks for, told it's used: its commands are told one instance.
fn used(plugin: &mut dyn Plugin, call: u64, command: &str, input: serde_json::Value) -> Vec<Cmd> {
    plugin.update(Msg::Used { call, command: command.into(), input, caller: 1, given: None }, 0).cmds
}

fn done(call: u64, said: Result<serde_json::Value, tau_protocol::Error>) -> Cmd {
    Cmd::Reply { call, part: Part::Done(said) }
}

#[test]
fn commands_and_skills_are_named_for_their_plugin_and_used() {
    let (_, plugin) = setup("call");
    let loaded = load(&plugin);
    let names: Vec<&str> = loaded.commands.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["chat.echo", "chat.spin", "chat.fail", "chat.open"]);
    assert_eq!(loaded.commands[0].command.input["required"], json!(["text"]));
    assert_eq!(loaded.skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["probing"]);
    let mut instance = plugin.open();
    instance.init(Flags::default(), 0);
    assert_eq!(used(&mut instance, 1, "echo", json!({ "text": "hello" })), [done(1, Ok(json!("hello")))]);
    let opened = used(&mut instance, 2, "open", json!({ "path": "/a" }));
    assert_eq!(opened, [Cmd::Start { plugin: "probe".into(), props: json!({ "path": "/a" }), show: false }, done(2, Ok(json!("opened")))]);
}

#[test]
fn a_spinning_command_is_stopped_and_answered() {
    let (_, plugin) = setup("spin");
    let mut instance = plugin.open();
    instance.init(Flags::default(), 0);
    let said = used(&mut instance, 3, "spin", json!({}));
    assert_eq!(said.last(), Some(&done(3, Err("it took too long, and was stopped".into()))));
    assert_eq!(used(&mut instance, 4, "echo", json!({ "text": "still here" })), [done(4, Ok(json!("still here")))]);
}

#[test]
fn a_panic_is_an_error() {
    let (_, plugin) = setup("fail");
    let mut instance = plugin.open();
    instance.init(Flags::default(), 0);
    let said = used(&mut instance, 5, "fail", json!({}));
    let Some(Cmd::Reply { call: 5, part: Part::Done(Err(why)) }) = said.last() else { panic!("{said:?}") };
    assert!(why.message.starts_with("it crashed"), "{why}");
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

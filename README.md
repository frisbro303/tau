<p align="center">
  <img src="assets/banner.png" alt="tau: a small coding agent, in a window" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-a798d7?labelColor=21252c" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/Rust-2024-a798d7?logo=rust&logoColor=white&labelColor=21252c" alt="Rust 2024">
  <img src="https://img.shields.io/badge/platform-macOS-a798d7?logo=apple&logoColor=white&labelColor=21252c" alt="macOS">
  <img src="https://img.shields.io/badge/UI-gpui-a798d7?labelColor=21252c" alt="gpui">
  <img src="https://img.shields.io/badge/plugins-WebAssembly-a798d7?logo=webassembly&logoColor=white&labelColor=21252c" alt="WebAssembly plugins">
  <img src="https://img.shields.io/badge/replies-Typst-a798d7?logo=typst&logoColor=white&labelColor=21252c" alt="Typst">
  <img src="https://img.shields.io/badge/models-Claude%20·%20Ollama%20·%20OpenAI--compatible-a798d7?labelColor=21252c" alt="Models">
</p>

**tau** (τ = 2π) is a native coding agent for macOS. The model gets four tools (`read`, `write`, `edit` and `bash`), all run by tau in Rust. Replies are typeset with Typst. Everything else on screen is a sandboxed WebAssembly plugin.

## Features

- **Any model.** Your Claude login (via the Agent SDK), the Anthropic API, Ollama, or any OpenAI-compatible server. You can switch mid-conversation.
- **Typeset replies.** Math, code and tables are rendered with Typst. Edits are shown as coloured diffs, and images and plots appear inline.
- **Many sessions.** Hidden sessions keep working, and the status bar tells you which ones need you. Every conversation is saved and can be found by its description (⌘P).
- **Plugins.** Each session is a WebAssembly plugin that only gets the capabilities it's granted. Chat, the Typst editor and the spaced-repetition trainer are all plugins.

## Quick start

```sh
(cd agent && npm install)     # Claude Agent SDK sidecar, once
claude auth login             # or set ANTHROPIC_API_KEY
cargo run
```

| Variable | Effect |
| --- | --- |
| `TAU_MODEL=claude/opus` | Start on a given model (`claude/…`, `anthropic/…`, `ollama/…`) |
| `ANTHROPIC_API_KEY=…` | Enable the `anthropic` provider |
| `TAU_DEBUG=1` | Log sidecar traffic to stderr |

You can add other OpenAI-compatible servers under `"providers"` in `~/.tau/settings.json`. To build the app bundle, run `script/bundle`, which writes `target/release/Tau.app`.

## Keys

| Key | |
| --- | --- |
| ⌘T / ⌘W | New session / close it (press twice if it's working) |
| ⌘P | Find a session, or start one from a plugin |
| ⌘⇧P | Commands |
| ⌃Tab, ⌥Tab | Previous session (hold to go further back) |
| ⌃J / ⌃K, ⌃U / ⌃D | Move through lists, or scroll |
| ⌘L | Learn |

## Architecture

```
crates/agent     providers, the agent loop, tools, plugin loading
crates/protocol  the plain-data protocol between tau and plugins
crates/app       the gpui app: window, surfaces, editor, Typst rendering
plugins/*        session plugins (wasm32-unknown-unknown)
wit/             plugin interfaces: plugin.wit (tools), session.wit (sessions)
agent/           Node sidecar for the Claude Agent SDK
```

Each plugin describes its UI as a tree of plain-data nodes, and tau draws it. Plugins run on their own threads, as a tree of instances. An instance can message only its owner and its children, and can do only what it's been granted (files, models, tools, clipboard and so on). The root is the built-in manager, which owns the window.

| Plugin | |
| --- | --- |
| `chat` | The conversation. Owns `agent`, `mistakes` and `editors` |
| `agent` | Runs the model with tau's tools and any tools other plugins offer |
| `mistakes` | Learns from Typst errors in replies and feeds the lessons back to the model |
| `editors` | Gives the model `open_editor`, which opens files in Sezai |
| `sezai` | A Typst editor with inline AI: continuations, rewrites, review |
| `learn` | Spaced repetition: courses, worked exercises, a grader |
| `inspector` | Shows the plugin tree and the messages passing through it |
| `ask`, `count` | Minimal examples of a session plugin and a tool plugin |

## Writing plugins

Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you before running a new or changed plugin.

```sh
rustup target add wasm32-unknown-unknown
script/plugin learn           # build plugins/learn into ~/.tau/plugins/
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. Plugins can also register *skills*: task instructions that the model reads on demand.

## Tests

```sh
cargo test --workspace
cargo test -p tau-agent -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

<p align="center">
  <img src="assets/banner.png" alt="tau" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/models-Claude%20·%20Ollama%20·%20OpenAI--compatible-blue" alt="Models">
</p>

**tau** (τ = 2π) is a native coding agent for macOS. The model gets four tools (`read`, `write`, `edit` and `bash`), all run by tau in Rust. Replies are typeset with Typst. Everything else on screen is a sandboxed WebAssembly plugin.

## Features

- **Any model.** Your Claude login (via the Agent SDK), the Anthropic API, Ollama, or any OpenAI-compatible server. You can switch mid-conversation.
- **Typeset replies.** Math, code and tables are rendered with Typst. Edits are shown as coloured diffs, and images and plots appear inline.
- **Many sessions.** Hidden sessions keep working, and the status bar tells you which ones need you. Every conversation is saved and can be found by its description (⌘P). New sessions of any plugin are started from the command palette (⌘⇧P).
- **Plugins.** Each session is a WebAssembly plugin that only gets the capabilities it's granted. Chat, the Typst editor and the spaced-repetition tutor are all plugins.

## Quick start

```sh
ollama pull qwen3:8b                 # a local model: tau finds a running Ollama by itself
TAU_MODEL=ollama/qwen3:8b cargo run
```

To use Claude instead, install the Agent SDK sidecar once with `(cd agent && npm install)`, then sign in with `claude auth login` or set `ANTHROPIC_API_KEY`.

| Variable | Effect |
| --- | --- |
| `TAU_MODEL=ollama/qwen3:8b` | Start on a given model (`ollama/…`, `claude/…`, `anthropic/…`) |
| `ANTHROPIC_API_KEY=…` | Enable the `anthropic` provider |
| `TAU_DEBUG=1` | Log sidecar traffic to stderr |

You can add other OpenAI-compatible servers under `"providers"` in `~/.tau/settings.json`. To build the app bundle, run `script/bundle`, which writes `target/release/Tau.app`.

## Keys

| Key | |
| --- | --- |
| ⌘T / ⌘W | New chat / close it (press twice if it's working) |
| ⌘P | Find a session |
| ⌘⇧P | Commands, including *New …* for each plugin (chat, Tutor, …) |
| ⌃Tab, ⌥Tab | Previous session (hold to go further back) |
| ⌃J / ⌃K, ⌃U / ⌃D | Move through lists, or scroll |
| ⌘L | Tutor (plugins can register commands and their keys) |

## Architecture

```
crates/host     providers (Claude SDK, Anthropic, OpenAI-compatible), tools, jobs, the plugin runtime
crates/protocol  the plain-data protocol between tau and plugins
crates/app       the gpui app: window, surfaces, editor, Typst rendering
plugins/core     plugins shipped in Tau.app (wasm32-unknown-unknown)
plugins/extended optional plugins, built and installed yourself
wit/             plugin interfaces: plugin.wit (tools), session.wit (sessions)
agent/           Node sidecar for the Claude Agent SDK
```

Each plugin describes its UI as a tree of plain-data nodes, and tau draws it. Plugins run on their own threads, as a tree of instances. An instance can message only its owner and its children, and can do only what it's been granted (files, models, tools, clipboard and so on). The root is the built-in manager, which owns the window.

| Core | |
| --- | --- |
| `chat` | The conversation and its agent, with tau's tools and those other plugins offer. Owns `mistakes` if installed, and the sessions its agent opens |
| `sezai` | A Typst editor with inline AI. The model opens files in it with `open_sezai` |

| Extended | |
| --- | --- |
| `tutor` | Spaced repetition: courses, worked exercises, a grader |
| `calendar` | Your calendar as `.ics` files, kept by an agent that proposes events from your mail |
| `mistakes` | Collects Typst errors in replies, locally, and feeds lessons back to the model |
| `inspector` | Shows the plugin tree and the messages passing through it |
| `ask`, `count` | Minimal examples of a session plugin and a tool plugin |

## Writing plugins

Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you before running a new or changed plugin.

```sh
rustup target add wasm32-unknown-unknown
script/plugin tutor           # build plugins/extended/tutor into ~/.tau/plugins/
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. Plugins can also register *skills*, task instructions that the model reads on demand, and *openers*, tools that open a session of the plugin beside the chat (as `open_sezai` does).

## Tests

```sh
cargo test --workspace
cargo test -p tau-host -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

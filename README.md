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
- **Plugins.** Each session is a WebAssembly plugin that only gets the capabilities it's granted. Chat is one; a Typst editor, a spaced-repetition tutor and a calendar are others you can build and install.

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
| ⌘⇧P | The session's actions, the plugins' commands (*New chat*, …), and tau's own |
| ⌃Tab, ⌥Tab | Previous session (hold to go further back) |
| ⌃J / ⌃K, ⌃U / ⌃D | Move through lists, or scroll |

## Architecture

![One instance, across the crates](docs/architecture.png)

```
crates/host     the tree of plugin instances and the manager at its root, the plugin runtime,
                providers (Claude SDK, Anthropic, OpenAI-compatible), tools, jobs, saved sessions
crates/protocol  the plain-data protocol between tau and plugins (PROTOCOL.md)
crates/sdk       writing a session plugin the Elm way: an App, and app! to build it
crates/app       the gpui app: the tree drawn in one window, fields, editor, Typst rendering
plugins/core     plugins shipped in Tau.app (wasm32-unknown-unknown)
plugins/extended optional plugins, built and installed yourself
wit/             plugin interfaces: plugin.wit (tools), app.wit (sessions)
agent/           Node sidecar for the Claude Agent SDK
```

A session plugin is written the Elm way: it keeps a model, updates it with what happens, and says how it is, whole, as a plain-data view: its UI, its blocks, its agents, the instances it owns, what it's subscribed to. Tau makes the world match the view, and does the one-off commands it asks for. Plugins run on their own threads, as a tree of instances. The tree (`crates/host/src/tree`) has no UI: it starts and closes the instances each view declares, sets up their agents, keeps their watches and clocks, saves them, and hands what's for the screen (fields, scrolling, picking, the clipboard) to the app, which draws every instance in one window (`crates/app/src/screen`). The diagram's source is `docs/architecture.typ`. An instance can message only its owner and its children, and can do only what it's been granted (files, models, tools, clipboard and so on). The root is the built-in manager, written the same way, which owns the window.

| Core | |
| --- | --- |
| `chat` | The conversation and its agent, with tau's tools and those other plugins offer. Owns `mistakes` if installed, and the sessions its agent opens |

The extended plugins are still written for the interface before this one, so tau refuses them until they're ported:

| Extended | |
| --- | --- |
| `sezai` | A Typst editor with inline AI. The model opens files in it with `open_sezai` |
| `tutor` | Spaced repetition: courses, worked exercises, a grader |
| `calendar` | Your calendar as `.ics` files, kept by an agent that proposes events from your mail |
| `mistakes` | Collects Typst errors in replies, locally, and feeds lessons back to the model |
| `inspector` | Shows the plugin tree and the messages passing through it |

## Writing plugins

Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you before running a new or changed plugin.

```sh
rustup target add wasm32-unknown-unknown
script/plugin chat            # build plugins/core/chat into ~/.tau/plugins/, in place of the shipped one
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. Plugins can also register *skills*, task instructions that the model reads on demand, and *openers*, tools that open a session of the plugin beside the chat (as `open_sezai` does).

## Tests

```sh
cargo test --workspace
cargo test -p tau-host -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

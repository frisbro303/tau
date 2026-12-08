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
- **Typeset replies.** Math, code and tables are rendered with Typst. Edits are shown as coloured diffs, and images and plots appear inline. Typst packages (`@preview/…`) are downloaded on first use into the cache the `typst` command uses.
- **Many sessions.** Hidden sessions keep working, and the status bar tells you which ones need you. Every conversation is saved and can be found by its description (⌘P). New sessions of any plugin are started from the command palette (⌘⇧P).
- **Plugins.** Each session is a WebAssembly plugin that only gets the capabilities it's granted. Chat, the editor (for Typst documents), the Planner (your day, planned from your mail and calendar in the background; ⌘D), Review (a guided tour through code or a change, a step at a time, where you comment and ask) and the tutor (courses you work through on a sheet as on paper, reviewed with spaced repetition) ship with tau.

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
crates/app       the gpui app: the tree drawn in one window, fields, the editor, Typst rendering
plugins/core     plugins shipped in Tau.app (wasm32-unknown-unknown)
plugins/extended optional plugins, built and installed yourself
wit/             the plugin interface (app.wit)
agent/           Node sidecar for the Claude Agent SDK
```

A plugin is written the Elm way: it keeps a model, updates it with what happens, and says how it is, whole, as a plain-data view: its UI, its blocks, its agents, the instances it owns. Tau makes the world match the view, and does the one-off commands it asks for. Plugins run on their own threads, as a tree of instances. The tree (`crates/host/src/tree`) has no UI: it starts and closes the instances each view declares, sets up their agents, saves them, and hands what's for the screen (fields, scrolling, the clipboard) to the app, which draws every instance in one window (`crates/app/src/screen`). The diagram's source is `docs/architecture.typ`. An instance can message only its owner and its children, and can do only what it's been granted (models, tools, the clipboard). The root is the built-in manager, written the same way, which owns the window.

| Core | |
| --- | --- |
| `chat` | The conversation and its agent, with tau's tools |
| `editor` | A Typst editor, as in the Sezai app: the text styled as it'll be typeset, Typst's errors underlined, saved as you type; packages and files next to it can be imported. On your models it suggests grammar and style fixes as you pause and rewrites the selection as you ask (⌘K). The model opens files in it with `editor_open` |
| `planner` | Your days, today and the week ahead, one at a time (← →): what's at a set time (meetings, appointments) and what to do (mail to answer, say), planned by an agent that reads your mail and calendar, only reading. It runs in the background from the start, on its own: it plans each morning from six and looks again every two hours. Any chat adds to it (`planner_add`) and tells its planner what you say (`planner_tell`), such as an answer to its question |
| `review` | A guided code review. A guide on Opus reads the code or the change (uncommitted work, a branch, a commit) with read-only tools, then lays out a tour: steps in the order that makes it easiest to understand, each a note, the code (the file's lines, numbered, or the diff) and what to look for. ↵ comments on a step; a line ending in `?`, or ⌘↵, asks the guide about it (a comment can be asked later too), ↵ alone goes on, ⇥ ⇧⇥ step; the outline shows where your comments are. At the end your comments are copied as Markdown or handed to a chat to fix. Started by a chat, which calls `review` when you ask it to review or walk you through code |
| `tutor` | Courses, a concept at a time: a slide, then cards on it, reviewed for years with FSRS. You write every answer on a sheet as on paper, the question typeset above and the math typeset as you write it: peek at a step (⌘.) or hand it in (⌘↵), and the next card comes at once while a grader on Opus marks it in the background, scoring it out of 100. FSRS schedules concepts by those scores, the card asked chosen by how your last answer went, and the marks are handed back when the pile's done. Slides teach with figures (diagrams and plots drawn in Typst) as well as words. You set the minutes a day, and the reviews and new concepts fit them, your pace learned from your log; the day's study time goes into the Planner. Courses are written in chat, with their sources (the skill `tutor-courses`); ⌘L opens it |

## Writing plugins

There's one kind of plugin: it can show sessions, give every agent tools and skills, or both. Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you before running a new or changed plugin.

```sh
rustup target add wasm32-unknown-unknown
script/plugin chat            # build plugins/core/chat into ~/.tau/plugins/, in place of the shipped one
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. From a shell, or an agent's turn, `script/relaunch` asks tau to relaunch the same way: once no session is working, the open ones reopened. `script/relaunch --now` kills it and opens it again, for a tau that's stuck or older than the script.

## Tests

```sh
cargo test --workspace
cargo test -p tau-host -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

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
- **Plugins.** Each session is a WebAssembly plugin that only gets the capabilities it's granted. Chat, the editor (a plain text editor for Typst and code), the Planner (your day, planned from your mail and calendar in the background; ⌘D), Review (a guided tour through code or a change, a step at a time, where you comment and ask), and Learn (a teacher that takes you through a codebase one idea at a time, asking a question after each) ship with tau.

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

You can add other OpenAI-compatible servers under `"providers"` in `~/.tau/settings.json`. To install tau, run `script/install`: it builds `Tau.app` (`script/bundle`, which writes `target/release/Tau.app`), swaps it into `/Applications` (or `$TAU_APPS`) whole, keeping the one it replaces in `~/.tau/removed/Tau-previous.app`, and relaunches a running tau into it or opens it. To hand it to someone else, `script/dmg` makes `target/release/Tau-<version>.dmg`, the app beside a link to `/Applications`, signed with your Developer ID; with `TAU_NOTARY=<profile>` (a profile saved by `xcrun notarytool store-credentials`) it's notarized and stapled too, so it opens without a warning. Claude models need Node.js on that Mac.

## Keys

| Key | |
| --- | --- |
| ⌘T / ⌘W | New chat / close it (press twice if it's working) |
| ⌘P | Find a session |
| ⇧Tab | In a chat: switch between auto mode (tools run) and manual mode (each tool call waits for you) |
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
| `editor` | A plain text editor for Typst and code: monospaced, line numbers, the syntax coloured by its language, saved as you type and following changes on disk; ⌘O opens a file, ⌘F finds, ⌘L goes to a line. Where there's a language server (rust-analyzer, tinymist, clangd, pyright, …) it's kept in step with what you type: problems are underlined, with the message at the cursor, a word's hover shows as the mouse rests on it, and ⌘-click goes to its definition. The model opens files in it with `editor_open` |
| `planner` | Your days, today and the week ahead, one at a time (← →): what's at a set time (meetings, appointments) and what to do (mail to answer, say), planned by an agent that reads your mail and calendar, only reading. It runs in the background from the start, on its own: it plans each morning from six and looks again every two hours. Any chat adds to it (`planner_add`) and tells its planner what you say (`planner_tell`), such as an answer to its question |
| `review` | A guided code review. A guide on Opus reads the code or the change (uncommitted work, a branch, a commit) with read-only tools, then lays out a tour of small steps, each one point to judge, grouped into parts and in the order that makes it easiest to understand: each a note, the code (the file's lines, numbered, or the diff) and what to look for. ↵ comments on a step; a line ending in `?`, or ⌘↵, asks the guide about it (a comment can be asked later too), ↵ alone goes on, ⇥ ⇧⇥ step; the outline shows where your comments are. At the end your comments are copied as Markdown or handed to a chat to fix. Started by a chat, which calls `review` when you ask it to review code |
| `learn` | Teaches a codebase. A teacher on Opus reads the code with read-only tools, then plans a lesson of small ideas, each building on the ones before, grouped into parts. Each idea shows a short explanation, the few lines of code it's about, an example, and one question. ↵ hands in your answer: the teacher marks it, and when it's not right explains that bit again and asks a new question, until you've got it (or you show the answer); only then does ⇥ go on. ⌘↵ or a leading `?` asks the teacher anything instead. The outline marks each idea understood at once, after another try, or shown; at the end, questions mixing ideas, the shaky ones first. Started by a chat, which calls `learn` when you ask to be taught how code works |

## Writing plugins

There's one kind of plugin: it can show sessions, give every agent tools and skills, or both. Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you before running a new or changed plugin.

```sh
rustup target add wasm32-unknown-unknown
script/plugin chat            # build plugins/core/chat into ~/.tau/plugins/, in place of the shipped one
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. From a shell, or an agent's turn, `script/install` installs a new build and relaunches into it; `script/relaunch` only asks tau to relaunch the same way: once no session is working, the open ones reopened. `script/relaunch --now` kills it and opens it again, for a tau that's stuck or older than the script.

## Tests

```sh
cargo test --workspace
cargo test -p tau-host -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

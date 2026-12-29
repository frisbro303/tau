<p align="center">
  <img src="assets/banner.png" alt="tau" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-blue" alt="GPL-3.0"></a>
  <img src="https://img.shields.io/badge/models-Claude%20·%20Ollama%20·%20OpenAI--compatible-blue" alt="Models">
</p>

**tau** (τ = 2π) is a native coding agent for macOS. The model's tools are plugins' commands: tau's own (`files`, `shell`, `web`, `typst`, `agent`) are built in, in Rust, and the others are its WebAssembly plugins'. Replies are typeset with Typst. Everything else on screen is a sandboxed WebAssembly plugin.

## Features

- **Any model.** Your Claude login (via the Agent SDK), the Anthropic API, Ollama, or any OpenAI-compatible server. You can switch mid-conversation.
- **Typeset replies.** Math, code and tables are rendered with Typst. Edits are shown as coloured diffs, and images and plots appear inline. Typst packages (`@preview/…`) are downloaded on first use into the cache the `typst` command uses.
- **Many sessions.** Hidden sessions keep working, and the status bar tells you which ones need you. Every conversation is saved and can be found by its description (⌘P). New sessions of any plugin are started from the command palette (⌘⇧P).
- **Plugins.** Each session is a WebAssembly plugin that can use only the commands it says it uses, which you accept when you install it. Chat, the editor (a plain text editor for Typst and code), the reader (PDFs, read with the model) and cards (flashcards, reviewed with spaced repetition) ship with tau; anything else is a plugin you write.

## Quick start

```sh
ollama pull qwen3:8b                 # a local model: tau finds a running Ollama by itself
TAU_MODEL=ollama/qwen3:8b cargo run
```

To use Claude instead, install the Agent SDK sidecar once with `(cd plugins/native/agent/sidecar && npm install)`, then sign in with `claude auth login` or set `ANTHROPIC_API_KEY`.

| Variable | Effect |
| --- | --- |
| `TAU_MODEL=ollama/qwen3:8b` | Start on a given model (`ollama/…`, `claude/…`, `anthropic/…`) |
| `ANTHROPIC_API_KEY=…` | Enable the `anthropic` provider |
| `TAU_DEBUG=1` | Log sidecar traffic to stderr |

What you want every session's model told (where your papers live, say) goes in `~/.tau/instructions.md`: it's added to every agent's instructions. tau's own prompt for the chat (who it is, and how it works) can be rewritten too: `/prompt` opens `~/.tau/prompt.md` in the editor, with tau's written there the first time, and what's there takes its place from the next turn on (the Typst rules for its replies stay; emptying the file brings tau's back). You can add other OpenAI-compatible servers under `"providers"` in `~/.tau/settings.json`. To install tau, run `script/install`: it builds `Tau.app` (`script/bundle`, which writes `target/release/Tau.app`), swaps it into `/Applications` (or `$TAU_APPS`) whole, keeping the one it replaces in `~/.tau/removed/Tau-previous.app`, and relaunches a running tau into it or opens it. To hand it to someone else, `script/dmg` makes `target/release/Tau-<version>.dmg`, the app beside a link to `/Applications`, signed with your Developer ID; with `TAU_NOTARY=<profile>` (a profile saved by `xcrun notarytool store-credentials`) it's notarized and stapled too, so it opens without a warning. Claude models need Node.js on that Mac.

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

![tau, across the crates](docs/architecture.png)

```
crates/protocol  the plain-data protocol between tau and plugins (PROTOCOL.md), its errors, and every command typed, its schema made from its type
crates/sdk       writing a plugin the Elm way: an App, and app! to build it; tasks, what waits written as async (a call, a while, a thread's work, what threads send); peeks, hovers on code kept; Typst helpers
crates/config    ~/.tau's files, and the settings in it, typed
crates/process   the processes tau starts: killed when it ends, run under the login PATH
crates/host      the tree of plugin instances and the manager at its root, the commands they use,
                 the plugin runtime, saved sessions
crates/typeset   Typst: replies and math typeset, code coloured, packages fetched; no UI
crates/app       the gpui app: the tree drawn in one window, fields, the editor, the transcript
plugins/native   tau's own plugins, in Rust, built in: agent (a conversation's turns: providers, the Claude
                 SDK's sidecar, the tunnel to a model machine), files, shell (and its jobs), web, typst, ghost,
                 lsp (language servers)
plugins/wasm     plugins shipped in Tau.app (wasm32-unknown-unknown): chat, the editor, the reader and cards
plugins/shared   what shipped plugins share: deck-log, the flashcard deck's log (cards, reader)
plugins/extended optional plugins, built and installed yourself
wit/             the plugin interface (app.wit)
```

Only `app` knows gpui.

A plugin is written the Elm way: it keeps a model, updates it with what happens, and says how it is, whole, as a plain-data view: its UI, its blocks, the instances it owns. Tau makes the world match the view, and does the one-off commands it asks for. Plugins run on their own threads, as a tree of instances. The tree (`crates/host/src/tree`) has no UI: it starts and closes the instances each view declares, routes the commands they use, saves them, and hands what's for the screen (fields, scrolling, the clipboard) to the app, which draws every instance in one window (`crates/app/src/screen`). The diagram's source is `docs/architecture.typ`. An instance can message only its owner and its children, and can use only the commands its manifest lists. A plugin's commands are told one instance of it, kept for them and not a session, which answers whenever it's ready: tau's own plugins (`plugins/native`) are apps like any other, written in Rust and built in, and an instance's agents are the `agent` plugin's: the SDK sets up those an app declares, and the plugin tells it what they say, shows whether a turn runs and keeps their conversation with its session, as any plugin built in may for those that use it. The root is the built-in manager, written the same way, which owns the window.

| Core | |
| --- | --- |
| `chat` | The conversation and its agent, its tools the commands it uses (files, shell, web, cards, the editor and the reader); what waits for you is asked in tau's strip at the bottom of the window. Pressing "N jobs running" in the status bar (or `/jobs`) opens its background jobs: each one's state, its output as it comes, and a kill button |
| `editor` | A plain text editor for Typst and code, one session with the files open in it as buffers (a tab each, ⌘⇧\[ and ⌘⇧\] to step through them, ⌘⇧W or × to close one; each keeps its own undo and language server): monospaced, line numbers, the syntax coloured by its language, saved as you type (quietly: nothing flickers to say so) and following changes on disk; ⌘F finds (⌘⌥F replaces too: ↵ one at a time, ⌘↵ all), ⌘L goes to a line. In code, once typing pauses at the end of a line, what's likely next on it is shown grey after the cursor (asked of tau's `ghost` plugin, written by Claude Haiku, with your Anthropic API key; `"completion": {"model": "off"}` in `~/.tau/settings.json` turns it off, or names another model): Tab takes it, typing what it says goes along it, anything else lets it go. ⌘⇧V shows a Typst file typeset beside it, every page, redrawn as you type (what it imports and shows found from its folder; while what's written doesn't compile, the last pages stay, with why above them); ⌘⇧V again hides it. In code, Tab and ⇧Tab indent and dedent the lines selected (by the file's own step), ⌘/ comments them or uncomments them, brackets and quotes close as they're opened (typing the closing one steps over it, Backspace takes an empty pair), and Enter between braces opens them up. Where there's a language server (rust-analyzer, tinymist, clangd, pyright, …) it's kept in step with what you type: problems are underlined, with the message at the cursor, a word's hover shows as the mouse rests on it, ⌘-click goes to its definition, and what could be typed is offered as you type a word (or after `.` and `::`): ↑↓ or ⌃P ⌃N to pick, Tab or Enter to take it, Esc to dismiss. Files open in it from the chat: the model opens them with `editor_open` (at a line, if it gives one: where it left you something to write), and a file a tool read or changed opens when pressed |
| `cards` | Flashcards, reviewed as Ripple reviews them: a card's front, Space (or Enter) shows the answer, then 1–4 rate it Again, Hard, Good or Easy (Space: Good), and FSRS says when it's next due (90% recall wanted, 20 new cards a day; every rating, a new card's first too, is scheduled by FSRS, a day at least). FSRS's weights are learnt from your own reviews once there are 32 to learn from (a card seen before, a day or more on), and again every 20 more, in the background: kept only if they predict what you recalled better than the defaults (Settings shows how well, and turns it off). A (or ⋯ › Ask about it) opens a thread under the card, as in the reader: ask about it and the model answers knowing the card and its source (till you've seen the answer, it gives no hints: only what you need to know to answer it yourself, a term the question uses, say); Esc puts it away (A brings it back), and it's gone with the card once you rate it. The ⋯ menu also resets a card as new, defers it two days or deletes it. A card from the reader shows its source under the answer: resting on it shows the passage, pressing it opens the PDF there. The deck is a log of what was done, `~/.tau/cards.jsonl`. How cards are written (one thing to recall each, and so on) is Cards' skill `flashcards`, the one place it's said: the reader's models follow it, and a chat's model reads it before it calls `cards_add`. Cards come in by its tool `cards_add`, which turns away a card whose front asks what one in the deck does already: the reader calls it once you accept a card, and when the model calls it from a chat, the card is shown and waits for you to add or discard it, in auto mode too. ⌘R (or ⌘⇧P "Review cards") opens it, as a passing view: once there's a deck it's always among those ⌥Tab goes to (last, from when tau starts), but it isn't kept in the history (⌘P doesn't find it). As in Ripple, a bar at the top goes to Stats (S: the totals, due, reviewed today, new, the daily streak and what's retained now; reviews a day by rating; the forecast; and the share of each rating) and Settings (, : desired retention, new cards a day, how far Defer goes), and Esc comes back to reviewing |
| `reader` | A PDF, page by page. Scroll and swipe to move, + and − to zoom (0 back to the window's width). Select a passage, then press 1 (or Enter) to ask about it, 2 to highlight it (a right-click takes a highlight away) or 3 to have the model write a flashcard from it (a definition, a statement, what a notation means; or, where a picture is what's to remember, "Sketch …" with a figure drawn in CeTZ as its answer) (more than one if the passage holds a few separate things, each asking one thing): they're shown under the passage, each to add or discard, and Enter adds them all to Cards (with the passage as their source) while Esc discards them. A passage stays lit by what was made of it: yellow highlighted, amber a thread, green a flashcard (a right-click takes a highlight away; a flashcard's mark stays, and pressing it shows its cards). A proposed card the deck has already is marked so, and adding skips it. Asking opens a thread over the page beside it, its answers linking to places in the document (pressing one goes there and lights it up, resting on one shows that part of the page). A thread can make flashcards too: ask it for one ("make a card of the second condition", or just "make a card" for what it's been about); they're proposed under the passage as above, the thread put away so they're seen. Esc closes a thread and it stays as a note, its passage lit: pressing it opens the thread again, with all that was said, and a right-click deletes it (⌘Z brings back a thread or highlight taken away). O shows the PDF's outline, if it has one, in a panel at the left, its sections indented by level: the section being read is marked, and pressing a section goes to it (O or Esc hides it). What's made of a PDF (threads, highlights, flashcard marks, where it was read) is kept with the PDF, in `~/.tau/reader/`, not in the session: opened again from anywhere, it's all there. PDFs open in it from the chat, or when the model calls `reader_open` |

## Writing plugins

There's one kind of plugin: it can show sessions, give commands (an agent's tools) and skills, or both, and use other plugins' commands. Plugins link nothing, not even WASI, so they can only use the host interface. Any `.wasm` file in `~/.tau/plugins/` gets loaded. Tau asks you, in its strip, before installing a new or changed plugin, showing the commands it uses.

```sh
rustup target add wasm32-unknown-unknown
script/plugin chat            # build plugins/wasm/chat into ~/.tau/plugins/, in place of the shipped one
```

Sessions pick up a rebuilt plugin once they're idle, and keep their state. You can also reload at once from ⌘⇧P. When working on tau inside tau, use **Reload plugins** and **Relaunch Tau**. From a shell, or an agent's turn, `script/install` installs a new build and relaunches into it; `script/relaunch` only asks tau to relaunch the same way: once no session's model is working (jobs running in the background don't hold it back: they're stopped), the open ones reopened. `script/relaunch --now` kills it and opens it again, for a tau that's stuck or older than the script.

## Tests

```sh
cargo test --workspace
cargo test -p tau-host -- --ignored   # live, uses your Claude login
```

## License

[GPL-3.0-or-later](LICENSE)

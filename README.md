# tau

τ = 2π: a small coding agent, in a gpui window.

Models come from providers (`crates/agent/src/provider.rs`): `claude` (your Claude login, below),
`anthropic` (with an API key), `ollama` (when it's running), and any OpenAI-compatible server listed
in `~/.tau/settings.json` under `"providers"`. Switching to another (⌘⇧P, Switch to…) goes on with the conversation.

Claude is reached through the Claude Agent SDK, under your Claude login (`claude auth login`), in a
Node sidecar (`agent/sidecar.mjs`). Claude Code's own tools, settings, hooks and MCP servers are all
off: the model's only tools are tau's (`read`, `write`, `edit`, `bash`), and each call is run by tau,
in Rust (`crates/agent/src/tools.rs`).

A new session starts on the model last used (`~/.tau/model`), or Claude Opus if none has been.

```sh
(cd agent && npm install)          # the Agent SDK, once
cargo run
TAU_MODEL=claude/opus cargo run             # any provider's model: claude/…, anthropic/…, ollama/…
ANTHROPIC_API_KEY=… cargo run                # adds the `anthropic` provider (the Messages API)
TAU_DEBUG=1 cargo run              # the sidecar's traffic, on stderr
```

Each `edit` and `write` shows a coloured diff, and replies can show images and plots with
`#image("/path.png")`.

`read` also shows the model an image (PNG, JPEG, GIF, WebP), so a screenshot dropped on the window
can be looked at.

Conversations are saved after each turn, as `~/.tau/sessions/<id>.json`. Each has a description,
which the model keeps up to date as the work changes; ⌘P finds them by it. Start over
(⌘⇧P) begins a new conversation.

Commands run in your home folder, and relative paths are from there.

## Sessions

Several can be open at once, and the hidden ones go on working. Each tells the manager how it
stands (`Presence`, sent as often as it likes; tau passes it on only when it's changed): its
commands, its status, what waits in it, and a key of its own. The status bar, under whichever is
shown, is the manager's: how many are open and working, and what's waiting for you in the others
(click it to go there): a turn ended unseen, or what a session says waits in it (learn's cards
due, say). On its right is the shown session's own status: chat's model and context, learn's
cards due.

Every key that works wherever you are is the manager's, declared as data (`Effect::Shortcuts`),
which tau binds; its own come first, so no session can take them.

- ⌘T: a new session. ⌘W: close it (it stays saved); while it's working, press twice.
- ⌃Tab or ⌥Tab: the session used before. Keep ⌃ or ⌥ held to go further back (⇧: the other way).
- ⌃J / ⌃K: down and up in a list of sessions or commands; with no list open, scroll the conversation.
- ⌃U / ⌃D: the same, faster: six rows in a list, half a screen in the conversation.
- ⌘⇧P: the commands, over whatever's shown: the shown session's first (sent the one picked,
  `Do`), then tau's own.
- A session's own key: shows it from anywhere, and is in ⌘⇧P as "Go to …". ⌘L: learn.
- ⌘P: find a session, open or saved, by its description, or start one of a plugin's. Which are
  open is each run of tau's own.

## Surfaces: tau is the vessel

Everything on screen is a surface: a plugin, and what it lays out (`crates/app/src/surface/`).
Tau tells the plugin what happens, and does what it asks, all in plain data (`crates/protocol`):
it draws the plugin's layout of nodes (text, Typst, whole documents, code, diffs, rows, frames,
buttons, columns, splits), and hosts the parts that place things: the blocks it shows (scrolled,
typeset, selectable), the fields typed in, editors (`crates/app/src/ui/editor.rs`, their changes
told as they happen), and other surfaces. It runs the plugin's agents, and
saves what it gives. It tells the plugin the time when it opens (`Clock`), watches the files it
asks it to (`Watch`, told as `Changed` once they've been quiet a moment), and checks its Typst
(`Check`: a newer check of the same id takes the place of one not yet begun).

The kit has two rules, so a layout means one thing. In a row, each node is as wide as it needs;
those that grow (fields, editors, blocks, sessions, what's typeset, text marked to, `Space`, and
whatever has one of these in it: `Node::grows`) share what's left, and `Space` puts what follows
at the row's end. And one field of a surface takes what's typed: the one its plugin last asked
for (`FocusField`), or else the one that last came into its layout; when that one goes, the one
that had it before takes it back. With none, the surface takes what's typed itself: each key
(characters as `Key::Char`, and Enter, Escape, Tab, ↑ and ↓) is told to its plugin, but not those
with ⌘ or ⌃, which stay the window's.

Each plugin runs on a thread of its own (`crates/app/src/running.rs`): what
it asks for is done on the window's as it comes, so none holds up the window or another; what it
asks of an editor is moved past what's been typed since.

Plugin instances make a tree. Each is owned by the one that started it (`Start`), runs on a
thread of its own, and may message only its owner and those it owns (`Send`, told as
`Message`). Messages are typed (`Message` in `crates/protocol`): each variant says what it's
for and who it goes to. Beyond its own surface, it may do only what it's been granted (`Grant`): files under
a path, asking the user to pick one, agents on the user's models, tau's tools for them, the
clipboard, having those it owns shown in the window, and seeing the whole tree. Its owner grants it, of what the owner
has, and can take it back, from it and all it owns. An instance is closed with its owner, and
saved with it: a chat comes back with its agent and the editors it opened. What it owns,
restored, it's told of (`Open`) before it's opened.

The root is tau's manager (`crates/app/src/manager.rs`), built in, with every grant: the window
is its surface. It owns the sessions started from it (⌘T, ⌘P), with every grant, and shows
those their owners present; which is shown, and what ⌘T, ⌘W, ⌘P and ⌃Tab do, are its. A session
asks it for the finder, another session, or to be closed by message (`Find`, `Go`, `Close`).

Chat (`plugins/chat`) is one: its conversation, the queue and the prompt are its layout, and its
status is told the manager. The rest is done by those it owns, each given only its part of what
chat's been given, as it's given it (a chat another session starts is given its grants after it
opens):

- `agent` (`plugins/agent`), with the models and tau's tools: the model, set up as tau. Chat
  sends it what to do (`Command`) and is told what it hears (`Heard`). Its tools are tau's and
  those offered it by the others (`Offer`); chat calls them on whoever offered (`Call`,
  `Answer`). What the others say the model's to know (`Context`) goes with what's sent next; a
  chat's owner may tell it too (learn tells a chat it owns what's being studied).
  A session counts as working, for the manager, while its agent does.
- `mistakes` (`plugins/mistakes`): when part of a reply doesn't typeset, tau tells chat
  (`Untypeset`), which tells all it owns. Mistakes keeps them by kind in its plugin's memory
  (`Remember`, in `~/.tau/memory/`, shared by all its instances), and tells the agent of each
  (`typst-failed`) and the lessons, the most common first, each with an example and how to avoid
  it (`typst-lessons`), once when they change.
- `editors` (`plugins/editors`), with files, models and the window: it offers the agent
  `open_editor`, and opens each file in a sezai of its own, which it grants the file and models,
  tells the file, and presents, next to the chat in the window (⌥Tab goes to it).

The inspector (`plugins/inspector`, from ⌘P) shows the tree: each instance, its plugin, what
it's about, what it's been given and whether it's working, and the last messages between them
(tau keeps the last 300 as it carries them), a run of one kind between the same two counted as
one. Seeing the tree is a grant like the others (`Inspect`), and only looks.

Sezai (`plugins/sezai`) is Sezai's editor for a Typst document. It's styled as it'll
be typeset (markup hidden but where the cursor is, in a column like the document's page), saved
as it's typed, checked by Typst, and what changes the file on disk comes into it. Its AI is
Sezai's, inline (Tab means yes, Esc no): continuations as you pause (⌘↵ for more), ⌘K to rewrite
the selection as a diff, grammar and style suggestions underlined as you go, and ⌘R review notes;
⌘' goes to the next of them. Haiku writes continuations; Sonnet the rest.

The editor (`crates/app/src/ui/editor.rs`) knows nothing of Typst: its plugin says how the text
looks (marks: styled, hidden, or shown as something else), how wide its page is, and what its
keys do: each one bound to something the editor does (move, select, delete, undo), or told to
the plugin. Sezai's keymap is in the plugin, so it changes when the plugin's reloaded.

A plugin's paths are full ones, or start with `~/`, the user's home folder.

What the user picks for an instance (a file to open, a folder, or where to save one) is its to
use too, given by the user. What it's been granted is kept with the session.

Plugins are WebAssembly (`wit/session.wit`), with nothing linked into them, each built on its own;
`script/bundle` ships chat, agent, mistakes, editors, sezai and the inspector in `Tau.app`.

## Plugins

The `.wasm` files in `~/.tau/plugins/` are plugins, of two kinds. A tool plugin
(`wit/plugin.wit`) gives the model tools, whichever provider runs. A session plugin
(`wit/session.wit`) runs sessions, as chat does: ⌘P offers a new session of each. The first time
one is opened, tau asks whether it may run (nothing of it runs till then), and asks again if its
file changes; what's allowed is kept in `~/.tau/allowed.json`. Tau's own (chat and those it starts)
are allowed from the start. A session plugin says which protocol it was built against
(`protocol`, from `crates/protocol`'s source); one built for another tau isn't run, and says so,
and of tau's own the newer build is taken only if it fits the tau that's running.

Either kind may register skills too (the `skilled` and `skilled-session` worlds): instructions
for a kind of task, each a name, a line on when it's for, and its text. Every agent's system prompt
lists them by name and line, and the model reads one with the `skill` tool when a task is what
it's for. Learn's tells chat how to write and change its courses.

They're loaded in the background as tau starts (`crates/agent/src/plugins.rs`). Each is compiled
once, the machine code kept in `~/.tau/cache/plugins/`. Plugins (⌘⇧P, in a chat) lists them.

A plugin can do nothing but what that interface has: tau links nothing else into it, not even
WASI. It works on what it's given.

`plugins/count` is an example, in Rust:

```sh
rustup target add wasm32-unknown-unknown    # once
(cd plugins/count && cargo build --release --target wasm32-unknown-unknown)
mkdir -p ~/.tau/plugins && cp plugins/count/target/wasm32-unknown-unknown/release/count.wasm ~/.tau/plugins/
```

To work on a session plugin, `script/plugin <name>` builds `plugins/<name>` into `~/.tau/plugins/`
(alone, it builds chat, whose `chat.wasm` there then stands in for the one `Tau.app` ships; delete it
to go back). Tau's own are always allowed.
Sessions using it reload it by themselves once idle, keeping what was said and their agents; Reload
this session's plugin (⌘⇧P) reloads it at once. Allow it with “Always allow this file” and rebuilds don't ask.

`plugins/ask` is a session plugin: questions answered by an agent with no tools. It's built and
installed the same way.

`script/bundle` builds `target/release/Tau.app`, with its icon (τ, drawn by `script/icon.swift`).

Working on tau in tau, two of the manager's commands (in ⌘P and ⌘⇧P)
take up what's been built:

- Relaunch Tau: once nothing's working (asked again, at once), what each session last gave is
  saved, tau quits, and opens again from its app as it is now (`script/bundle` builds it in
  place), the sessions that were open reopened, the one shown first.
- Reload plugins: tau's own plugins are the app's or the ones built in
  `plugins/<name>` where tau was built, whichever is newer; every instance whose plugin has a
  newer build takes it up once it's idle, keeping what it saved; and the tool plugins and every
  plugin's skills are read again from `~/.tau/plugins/`. So
  `(cd plugins/chat && cargo build --release --target wasm32-unknown-unknown)`, then this.

Once tau itself has been rebuilt, it takes up no plugin till it's relaunched: they may be the new
tau's.

Tests: `cargo test --workspace`; live, under your login: `cargo test -p tau-agent -- --ignored`.

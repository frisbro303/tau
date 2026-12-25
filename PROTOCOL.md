# tau's plugin protocol

`crates/protocol`, `wit/app.wit`. There's one kind of plugin. It's written the Elm way: it
keeps a model, updates it with what happens, and says how it is, whole, as a `View`. Tau makes
the world match the view, and does the one-off `Cmd`s it asks for. A plugin is refused only when
its major version differs from tau's. What it shows, if anything, is up to it: its manifest can
give every agent tools and skills as well, or only those.

![One instance, across the crates](docs/architecture.png)

In tau, every instance is in the tree (`crates/host/src/tree`), which makes the world match its
view and does what it asks for; what's for the screen, the tree hands to the app, which draws
them all in one window (`crates/app/src/screen`).

## The world

```wit
world app {
  export manifest: func() -> string;                    // a Manifest
  export init: func(given: string, now: u64) -> string; // Flags in, a Step out
  export update: func(msg: string, now: u64) -> string; // a Msg in, a Step out
  export save: func() -> option<string>;                // what's kept of it
}
```

Everything crosses as JSON of `tau-protocol`'s types. A `Step` is what an instance answers:

```rust
struct Step { cmds: Vec<Cmd>, view: Option<View> }   // view: None, as it was
```

Plugins are written against `tau-sdk` (`crates/sdk`), and `tau_sdk::app!(MyApp)` makes the world:

```rust
trait App {
    fn manifest() -> Manifest;
    fn init(flags: Flags) -> (Self, Vec<Cmd>);
    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd>;
    fn view(&self) -> View;
    fn save(&self) -> Option<String>;
}
```

`Runtime<A>` calls `view` after each `init` and `update`, and sends a block's node only when
it's changed since it was last sent.

## View: how it is

```rust
struct View {
    title: String,              // what it's listed as
    listed: bool,               // kept in the finder's history once saved
    ui: Option<Node>,           // what's drawn
    blocks: Vec<Shown>,         // the transcript, in order
    presence: Option<Presence>, // its actions in ⌘⇧P, its status, what waits in it
    children: Vec<Child>,       // the instances it owns
    agents: Vec<Agent>,         // its agents, as they're set up
}
```

Tau compares each view with the last:

- **Blocks** are drawn where `ui` has `Node::Blocks`. A `Shown` with no node is as it was; one
  left out is gone.
- **Children** are named by their owner. Tau starts those new (`plugin`, or the saved
  `session`), closes those gone, and tells a child its `props` (`Flags.props`, then
  `Msg::Props`) and its grants (`Flags.grants`, then `Msg::Grants`) as they change. It's drawn
  where the owner's `ui` has `Node::Child { id }`. An owner gives only what it has. A child
  `optional` is started only if its plugin is there; one that can't be started is told
  `Msg::Ended`.
- **Agents** are set up when declared, and anew when their setup changes, before the commands
  of the update that changed it; one no longer declared is stopped. Agents need
  `Grant::Models`, and tau's tools `Grant::Tools`.
- **Presence** and **title** are read by the manager.

When it's the user's move is tau's to see: a turn's end (`Heard::Done`) answered without
another turn started. Closed, an instance is told `Closing`, and its agents are stopped.

## Node: what's drawn

A thin kit over gpui: boxes and text, laid out by flex, colored from the theme. It's all in
`crates/protocol/src/ui.rs`, and drawn by `crates/app/src/nodes.rs`.

```rust
div().row().gap(8).pad(12, 8).fill(Color::Surface).round(6).press("open")
    .child(text("name").bold())
    .child(Node::Clock { since })
```

- `Div`: its children in a column, or a `row`; `gap`, `pad`, `grow`, `width`, `center`;
  `fill`, `border`, `rule` (a line along its top), `round`, `shadow`; `press` (told as
  `Pressed`) with a `hover` fill; the `color`, `size`, `bold` and `mono` of the text in it.
  One with `float` is drawn over the rest of the one it's in, that far from its top.
- `Text`: one run of it, with its own `color`, `size` and `bold`; in a row it `grow`s or
  takes a `width`.
- `Typst { source, whole }`: typeset, in the theme's colors as `tau.accent`, `tau.passed` and
  so on. A reply (not `whole`) is shown as far as it compiles while it's written; code and
  diffs are Typst too, written by the plugin.
- `Graph`: dots, lines between them and areas around them, placed by the plugin and fitted
  by tau to the room there is; the user pans by dragging and zooms by scrolling. Over a dot,
  it and the dots joined to it are bright and named, the rest faint; a dot with a `press` is
  told as `Pressed` when it's clicked. The plugin can mark one dot `selected` (ringed, named,
  and panned into view when it changes), and zoom it by steps (`zooms`, each step a change) or
  fit it again (`fits`, likewise). It can mark an `area` too (ringed and named), and `frame` one:
  zoomed to fill the view when it changes, or when `fits` does (none: all of it).
- `Clock { since }`: the time since then, ticking. `Field { id, placeholder }`: a line to
  type in. `Child { id }` and `Blocks { empty }`: where a child and the transcript go.
- `Editor`: text to write, many lines, in a column like a page's (`width`, `page`, `font`,
  `size`, `leading`). Its changes are told as they happen (`Edited { from, to, text }`, byte
  offsets of the text as it was), and its selection (`Selected`); its plugin changes part of it
  with `Edit`, all of it with `SetField`, moves the selection with `Select`, and says how it
  looks with `Mark`: parts styled (struck out, say), hidden, shown as something else, or
  typeset by Typst. The keys it lists in `keys` (`cmd-k`, `tab`) are told its plugin as
  `Key { field, key: Shortcut }` instead of doing what they'd do. What it asks of an editor,
  answering what was typed since, is moved past that. With `language` (a file's name or
  extension) the app colours its syntax itself, Typst's by Typst's parser and code's by
  syntect, under the plugin's marks; `code` sets it in the mono font with line numbers and the
  cursor's line shaded.

Colors are the theme's, by name (`Color::Accent`, `Color::Failed`, …), never values: a
plugin looks right in every theme.

## Cmd: what it asks for

What isn't a part of how it is: `Agent(id, Command)`, `Send { to, body }` (to its owner, or a
child by name), the fields' (`SetField`, `FocusField`, and an editor's `Edit`, `Select` and `Mark`),
`Scroll`, `Copy` (`Grant::Clipboard`), files (`Read`, `Write`, `Append`, and `List` for what's in a folder:
`Grant::Files`; `~/` is the user's home, and a file's folders are made), `Clock` (the time, and the local zone), `Check` (what
Typst finds wrong in a source, its packages fetched, and with `Grant::Files` the files in its
`root` folder readable), `Wake { after, tag }`, `Start` (a session), `Answer` (a call's),
`ListPlugins` and `Save`; and the manager's `Ask(Request)`. What answers, answers as a `Msg`. A
line set as it was before what's been typed in it since keeps what's typed.

`Save` saves it: tau calls `save`, and keeps that as `"model"`, beside what's tau's (its title,
its agents' conversations, and its children's sessions by name). A plugin that saves nothing
after it saved something starts a new session; the old one stays.

## Msg: what happens

Input (`Key`, `Typed`, `Entered`, `Edited`, `Selected`, `Pressed`), its agents
(`Agent(id, Heard)`), the tree (`Owner(Message)`, `Child { id, body }`, `Ended`, `Props`,
`Grants`), a tool's `Call`, answers to commands (`Read`, `Wrote`, `Listed`, `Checked`, `Woke`, `Clock`, `Plugins`,
`Failed`), and `Closing`. The manager's own: `Open`, `Sessions`, `Commands`, `Start`.

## Flags: what it starts with

What it saved, and its `props` and `grants` from its owner.

## The manifest

Read once from each build, once it's allowed: `name`, `protocol`, `commands` (in ⌘⇧P, on their
`keys`: run, a new instance with `{"command": id}` as its props, or with `one`, the session of it
open or saved last; with `background`, that one session runs from when tau starts, out of sight
till it's gone to, and closing it only hides it again), `tools` and `skills`.

- **Tools** are every agent's, known as `<plugin>_<name>` (or the plugin's name, if the two are
  the same). A call starts a fresh instance, given nothing, and tells it `Msg::Call { tool, input }`;
  it answers in that step, `Cmd::Answer(Ok(said))` or `Err(why)`, and is let go of. It may ask
  for a session too (`Cmd::Start`), of itself, say, to show what was called for.
- **Skills** are instructions for a kind of task: listed for every agent, read with the `skill` tool.

Any instance may ask for a session of a plugin with `Cmd::Start { plugin, props }`: the manager
opens it beside the one shown. Of a plugin with one session, while it has it, that one is given
the props instead (told as `Props`), where it is: a tool hands its session what was asked so.

## The manager

The window is tau's manager, an `App` like any other (`crates/host/src/tree/manager.rs`), at the
root of the tree. Its children are the sessions, its `ui` shows the one in front, and it's told
of every session (`Msg::Open`). It asks tau (`Cmd::Ask`) for what only it may: `Sessions`,
`Commands`, `ReloadPlugins`, `Restart` and `Reload`.

## Open to what the user builds

tau ships two plugins, chat and the editor, but the protocol isn't cut to what they use: it's
for the plugins the user writes too. What a plugin may want (sessions that run in the background,
tools and skills for every agent, children, its own UI) stays, used by a shipped plugin or not.

## No migrations

While tau is young, when what's saved changes shape, the saves are rewritten once, by a script
kept outside the repository; tau reads only the shape it writes.

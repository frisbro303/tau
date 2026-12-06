# tau's plugin protocol

`crates/protocol`, `wit/app.wit`. A session plugin is written the Elm way: it
keeps a model, updates it with what happens, and says how it is, whole, as a `View`. Tau makes
the world match the view, and does the one-off `Cmd`s it asks for. A plugin is refused only when
its major version differs from tau's.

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
    offers: Vec<Tool>,          // tools for its owner's agent
    children: Vec<Child>,       // the instances it owns
    agents: Vec<Agent>,         // its agents, as they're set up
    subs: Vec<Sub>,             // what it's told over time
}
```

Tau compares each view with the last:

- **Blocks** are drawn where `ui` has `Node::Blocks`. A `Shown` with no node is as it was; one
  left out is gone.
- **Children** are named by their owner. Tau starts those new (`plugin`, or the saved
  `session`), closes those gone, tells a child its `props` (`Flags.props`, then `Msg::Props`)
  and its grants (`Flags.grants`, then `Msg::Grants`) as they change, and places it: nowhere
  (`Place::None`), where the owner's `ui` has `Node::Child { id }` (`Place::Inline`), or in the
  window as a session of its own (`Place::Window`, with `Grant::Window`). An owner gives only
  what it has. A child `optional` is started only if its plugin is there; one that can't be
  started is told `Msg::Ended`, and so is one closed from the window: its owner lets it go.
- **Agents** are set up when declared, and anew when their setup changes, before the commands
  of the update that changed it; one no longer declared is stopped. Agents need
  `Grant::Models`, and tau's tools `Grant::Tools`.
- **Offers** changed are told to the owner as `Msg::Offered { child, tools }`; its agent calls
  them with `Message::Call`.
- **Subs**: `Watch(path)` tells `Changed(path)`; `Clock { every }` tells the time now, and then
  every so often.
- **Presence** and **title** are read by the manager.

When it's the user's move is tau's to see: a turn's end (`Heard::Done`) answered without
another turn started. Closed, an instance is told `Closing`, and its agents are stopped.

## Cmd: what it asks for

What isn't a part of how it is: `Agent(id, Command)`, `Send { to, body }` (to its owner, or a
child by name), `Go(child)` (a child in the window, shown), `Ask(Request)`, the fields'
(`SetField`, `Edit`, `Select`, `Mark`, `FocusField`), `Scroll`, `Pick`, `Read`, `Write`, `List`,
`Check`, `Copy`, `Remember`, `ListPlugins`, `Inspect`, `Save` and `Wake`. What answers, answers
as a `Msg`. Edits to an editor are moved past what's been typed since the plugin was told.

`Save` saves it: tau calls `save`, and keeps that as `"model"`, beside what's tau's (its title,
its agents' conversations, what the user picked for it, and its children's sessions by name).
A plugin that saves nothing after it saved something starts a new session; the old one stays.

## Msg: what happens

Input (`Key`, `Typed`, `Entered`, `Edited`, `Selected`, `Keystroke`, `Pressed`), its agents
(`Agent(id, Heard)`), the tree (`Owner(Message)`, `Child { id, body }`, `Offered`, `Ended`,
`Props`, `Grants`), answers to commands (`Picked`, `Read`, `Wrote`, `Files`, `Checked`,
`Inspected`, `Plugins`, `Woke`, `Failed`), subscriptions (`Changed`, `Clock`), `Untypeset`, and
`Closing`. The manager's own: `Open`, `Asked`, `Sessions`, `Commands`.

## Flags: what it starts with

What it saved, its `props` and `grants` from its owner, what its plugin remembered (`Remember`),
and the plugins' openers.

## The manifest

Read once from each build: `name`, `protocol`, `commands` (in ⌘⇧P, on their `keys`: run, a new
instance with `{"command": id}` as its props, or with `one`, the session of it open or saved
last), `openers` (tools that open an instance of it beside the chat that called one, the call's
input its props) and `skills`.

## The manager

The window is tau's manager, an `App` like any other (`crates/host/src/tree/manager.rs`), at the root of the tree. Its children
are the sessions, its `ui` shows the one in front, and it's told of every session in the window
(`Msg::Open`: its own, and those another presents). Anyone may ask it (`Cmd::Ask`) to `Find`,
`Go`, `Relaunch` or `ReloadPlugins`, told as `Msg::Asked`. What only it may ask, tau does:
`Sessions`, `Commands`, `Restart` and `Reload`.

## No migrations

While tau is young, when what's saved changes shape, the saves are rewritten once, by a script
kept outside the repository; tau reads only the shape it writes.

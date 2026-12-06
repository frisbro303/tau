# tau's plugin protocol, the Elm way

A design for the next version of the plugin protocol (major version 2). Today's protocol
(1.0, `crates/protocol`) has grown one effect at a time: events in, effects out, with the
plugin keeping its own state and declaring what it is (`Describe`, `Listed`, `Presence`,
`Shortcuts`, `Layout`) through a scattering of effects. This replaces that with the Elm
architecture.

## The idea

A plugin is three pure functions over a model it defines, and tau holds the model:

```rust
fn init(flags: Flags, saved: Option<Model>) -> (Model, Vec<Cmd>)
fn update(model: Model, msg: Msg) -> (Model, Vec<Cmd>)
fn view(model: &Model) -> View
```

and a fourth, for what it wants to hear about over time:

```rust
fn subscriptions(model: &Model) -> Vec<Sub>
```

- **What an instance is** (its UI, its title, its status, its keys, the tools it lends, its
  children, its agents) is a value: `view` returns it, whole, and tau makes the world match
  it, comparing it with the last one.
- **What it does to the world** (read a file, ask for a pick, run an agent's turn, copy, send a
  message) is a `Cmd`: the only effects there are. Each that answers, answers as a `Msg`.
- **What happens** (keys, typing, clicks, answers to commands, what agents hear, messages,
  timers) is a `Msg`, given to `update`.
- **What it waits on** (timers, watched files, the clock) is a `Sub`, declared, so tau starts
  and stops them to match, as it does the children.

Nothing a plugin is lives anywhere but its model; nothing it does happens anywhere but in its
commands.

## Instances, and what makes one a session

There's one kind of plugin. What an instance *is for* isn't the plugin's to say: it's decided
by how it's instanced, by its owner, which places it.

- **A session** is an instance placed in the window: the manager's children, and any child its
  owner places there (`Place::Window`), as chat does a Sezai its agent opens. The manager lists
  it in ⌃Tab and ⌘P, shows its title and presence in the status bar, binds its keys while it's
  shown, and keeps it in history if it's `listed`.
- **Embedded**, it's placed in its owner's UI (`Place::Inline`, where the owner's `ui` has
  `Node::Child { key }`): a Sezai inside a Tutor slide, a chat under an exercise, a calendar's
  day inside a chat's reply. Its `ui` is drawn there; its title is its owner's to show or not.
- **Unplaced**, it's not drawn at all (`Place::None`): `mistakes`, a worker an instance runs
  beside it.
- **Run for a moment**, it's instanced to answer and be dropped: a command from ⌘⇧P, run in a
  throwaway instance whose only output is its commands.

The same plugin can be all of these: a chat that's a session, embedded in Tutor, or unplaced
answering for another. `View` is the same in each; what of it matters depends on where the
instance is. Title, status, presence and `listed` mean most to a session, and are read by
whichever owner places it; `ui` means nothing when unplaced; keys work only while what holds
them is focused.

An instance is told how it was instanced in its `Flags`, and when that changes (a child moved
from inline to the window) as a `Msg::Placed`, so it may lay itself out for where it is: a
compact view inline, the full one as a session. It mustn't need to: a plugin that ignores where
it is works everywhere.

## Why

- **Saving is free.** tau keeps the model, so `save()`, `Effect::Save` and `Opened { saved }`
  go: an instance is saved by writing its model, and its children's.
- **Reloading is free.** A new build is given the same model (through `migrate`, if its shape
  changed). Nothing is lost, nothing's handed over by hand.
- **Declarations stop being messages.** The manager doesn't rebuild a picture of its sessions
  from what they've said (`Presence`, `Describe`, `Listed`, …): it reads their `View`s.
  Adding something an instance declares is adding a field to `View`, which old plugins
  leave at its default.
- **It's testable as data.** `update(model, msg)` and looking at what comes back; going back in
  time is replaying messages from a model.
- **It's what tau mostly is already.** Events in, effects out is Elm's `update`, and `Layout` is
  its `view`. What changes is where the state lives, and that declarations are gathered.

## View: what `view` returns

```rust
struct View {
    title: String,
    listed: bool,
    status: Status,
    ui: Node,
    presence: Presence,
    keys: Vec<Key>,
    offers: Vec<Tool>,
    children: Vec<Child>,
    agents: Vec<Agent>,
}

enum Status { Idle, Working, Waiting }

struct Presence {
    actions: Vec<Action>,
    status: Option<Node>,
    notice: Option<String>,
}

struct Child {
    key: u64,
    plugin: String,
    from: Option<Target>,
    props: Value,
    grants: Vec<Grant>,
    place: Place,
}

enum Place { None, Inline, Window }

struct Agent {
    id: AgentId,
    instructions: String,
    tools: Option<Vec<String>>,
    model: Option<String>,
    approve: bool,
}
```

Each field is one of today's effects or messages, made a value:

- `title` is `Describe`; `listed` is `Listed`.
- `status` is what `YourTurn` and the working state say: tau marks a session unseen when it
  goes to `Waiting` while hidden.
- `ui` is `Layout`, with the blocks it shows inside it (see *Blocks*, below).
- `presence` is `Message::Presence`, read by the owner instead of sent to it.
- `keys` is `Presence.shortcut` and the manager's `Shortcuts`: the keys an instance wants while
  it, or what it's placed in, is focused. (Keys that work while it's closed are the plugin's commands, in its manifest.)
- `offers` is `Message::Offer`: the tools it lends its owner's agents.
- `children` is `Start`, `StartIfThere`, `CloseSession`, `Grant`, `Revoke` and `Present`: tau
  starts what's new, closes what's gone, and gives and takes grants to match. `place` is where
  each goes: nowhere, in the owner's `ui` (at its `Node::Child { key }`, today's
  `Node::Session`), or in the window as a session. A child's
  `props` is what its owner tells it continually: today's `Message::Context`, the title an
  owner gives (`Do("title …")`), an opener's input (`Message::Open`).
- `agents` is `Agent(id, Command::Create(setup))` and `SetModel`: tau creates an agent when it
  appears, changes it when its fields change, and ends it when it's gone.

Fields may be added to `View` in a minor version; a plugin that doesn't know one leaves it
at its default.

### Blocks, and the cost of a whole view

A chat's transcript is large, and grows a token at a time: sending the whole view across the
WebAssembly boundary on each would be slow. So:

- A node can be **keyed and versioned**: `Node::Keyed { key, version, node }`. The plugin SDK
  remembers the versions it last sent, and sends `Node::Same { key }` for those unchanged, as
  Elm's `Html.Lazy` does. Only what changed crosses.
- A transcript block that grows (today's `Append`) is a keyed block whose text has only grown:
  tau sees the old text is a prefix of the new, and typesets only what was added, as it does
  now.

## Cmd: the only effects

| Cmd | Answered by | Today |
| --- | --- | --- |
| `Read { path, tag }` | `Msg::Read { tag, text }` | `Read` / `Event::Read` |
| `Write { path, text, tag }` | `Msg::Wrote { tag, done }` | `Write` / `Wrote` |
| `List { path, tag }` | `Msg::Files { tag, files }` | `List` / `Files` |
| `Pick { what, tag }` | `Msg::Picked { tag, path }` | `Pick` / `Picked` |
| `Check { id, version, source }` | `Msg::Checked { id, version, problems }` | `Check` / `Checked` |
| `Run { agent, text }` | `Msg::Heard { agent, heard }`, as it comes | `Agent(id, Run)` |
| `Steer`, `Withdraw`, `Cancel`, `Clear`, `Jobs`, `KillJobs` | `Msg::Heard` | `Agent(id, …)` |
| `Allow`, `Refuse`, `Return` (a tool call) | | `Agent(id, …)` |
| `Send { to, body }` | | `Send` |
| `Answer { call, result }` | | `Message::Answer` |
| `Edit { field, from, to, text }` | | `Edit` |
| `SetField { field, text }` | | `SetField` |
| `Select { field, from, to }` | | `Select` |
| `FocusField(id)` | | `FocusField` |
| `Scroll(how)` | | `Scroll` |
| `Copy(text)` | | `Copy` |
| `Remember(text)` | | `Remember` (the plugin's, shared by its instances) |
| `Ask(request)` | the manager, up the tree | `Message::Find`, `Go`, `Close`, `Relaunch`, `ReloadPlugins` |

Answers carry the `tag` the command was given: a string the plugin chooses, so an answer finds
its way back to what asked (`"slide:groups/3"`). That's how a step in several parts is written:
each part a command, the next part where its answer arrives. A plugin that finds this tedious
uses a task library in the SDK (`read(slide).then(|text| ask(grader, text))`), which compiles to
commands and tags; the protocol doesn't change for it.

### Handled along the tree

A command goes first to the instance's owner, which may:

- **pass** it on, up;
- **narrow** it: a file outside what it gave, refused; a model other than allowed, refused;
- **handle** it itself, answering in the child's place;
- **refuse** it.

At the root, tau does it: the files, the models, the window, asking the user. **Grants are the
narrowing an owner does**: `Child.grants` says what passes, and tau applies it, so a plugin
doesn't have to handle anything to keep its children in bounds. A plugin that wants to handle
its children's commands itself (answering `Read` from memory, say, or a tool call from a tool
it lent) declares which, in `View`:

```rust
handles: Vec<String>
```

and is told them as `Msg::Handle { child, cmd, call }`, answering with `Cmd::Answer { call, … }`.

## Msg: what happens

| Msg | Today |
| --- | --- |
| `Key { field, key }` | `Key` |
| `Typed { field, text }` | `Typed` |
| `Entered { field, text, when }` | `Entered` |
| `Edited { field, from, to, text }` | `Edited` |
| `Selected { field, from, to }` | `Selected` |
| `Keystroke { field, name }` | `Keystroke` |
| `Pressed(what)` | `Pressed` |
| `Heard { agent, heard }` | `Agent(id, heard)` |
| `From { peer, body }` | `Message` |
| `Props(value)` | `Message::Context`, `Do("title …")`, `Message::Open` |
| `Child { key, view }` | `Message::Presence`, and `Open` for the manager |
| `Placed(place)` | |
| `Ended(key)` | `Ended` |
| `Handle { child, cmd, call }` | `Message::Call` |
| `Untypeset { block, text, why }` | `Untypeset` |
| `Closing` | `Closing` |
| answers to commands, by tag | `Read`, `Wrote`, `Files`, `Picked`, `Checked`, `Failed` |
| what subscriptions say | `Woke`, `Changed`, `Clock` |

`update` is given the time with each message (today's `now`), so it stays a function of what
it's given.

`Child { key, view }` is how an owner sees its children: the parts of their `View` an owner
may read (title, listed, status, presence, keys, offers), told when they change. The manager's
finder, status bar and keys are made from these, and an owner embedding a child may show its
title or status beside it; nothing else needs to be said up the tree.

## Sub: what it waits on

```rust
enum Sub {
    Timer { tag: String, at: u64 },
    Watch { path: String },
    Clock { every: u64 },
}
```

Today's `Wake`, `Watch`/`Unwatch` and `Clock`, made declarative: tau starts what's new and stops
what's gone. A timer set again with the same tag moves; one no longer declared doesn't fire.

## The manifest: what's the plugin's, not an instance's

What a plugin offers before any instance of it is open, read once from its build:

- `name`, `protocol`;
- `commands`: what it puts in ⌘⇧P, and on which keys, as now; run, a command is
  `init(Flags { how: How::Command { id, sessions }, .. })` in a throwaway instance, whose only output is its
  `Cmd::Ask`s (go to this session, start a new one);
- `openers`: tools that open an instance of it, as now, which the chat that called one places
  (beside it in the window, as Sezai is, or inline in its transcript);
- `skills`: as now.

## The manager

The manager stays tau's own, in Rust, and is written the same way: a model (the sessions open,
their order, the list open), `update`, and a `view` whose `children` are the sessions (each
`Place::Window`), whose `keys` are ⌘T, ⌘W, ⌘P, ⌘⇧P, ⌃Tab and the sessions' and
commands' keys, and whose `ui` is the window. What's manager-only today becomes its handling of
`Cmd::Ask` and of root commands:

| Today | Becomes |
| --- | --- |
| `Focus(key)` | which child its `ui` shows: its view |
| `Shortcuts(keys)` | its `keys`: its view |
| `Event::Open(open)` | `Msg::Child` from each session |
| `ListSessions` / `Sessions` | a root command, `Cmd::Sessions { tag }` |
| `ListCommands` / `Commands`, `Run` / `Commanded` | the manifests, read by tau; a command run is the throwaway `init` above |
| `Relaunch`, `ReloadPlugins`, `Reload`, `Inspect`, `ListPlugins`, `ListOpeners` | root commands, refused below the root unless granted |

## Who keeps the model

In meaning, tau holds the model and `update` is pure. In practice, crossing the boundary with a
chat's whole model on every message would be slow, so an instance keeps the model it last
returned, and tau asks for it (`model() -> string`) when it saves, reloads or migrates. This is
only correct if `update` really is pure, which the SDK and its tests keep to: the test harness
round-trips the model through JSON between messages, and a plugin whose behaviour changes for it
is wrong.

## The SDK

Plugins are written against a small crate, `tau-sdk` (`crates/sdk`):

```rust
trait App {
    type Model: Serialize + DeserializeOwned + Default;
    const NAME: &'static str;
    fn init(flags: Flags, saved: Option<Self::Model>) -> (Self::Model, Vec<Cmd>);
    fn update(model: Self::Model, msg: Msg, now: u64) -> (Self::Model, Vec<Cmd>);
    fn view(model: &Self::Model) -> View;
    fn subscriptions(model: &Self::Model) -> Vec<Sub> { vec![] }
    fn migrate(old: Value) -> Option<Self::Model> { None }
}
```

`Runtime<A>` runs an `App` as a `tau_protocol::Plugin`, so a plugin's guest keeps a
`Runtime<MyApp>` where it kept its plugin. Over today's protocol (step 1, below):

- `Msg` is today's `Event`, except what the runtime makes plainer: a child's message, its start
  and its end come by the child's name (`Msg::Child`, `Started`, `Ended`), and a timer as
  `Msg::Woke(tag)`.
- `Cmd` is today's `Effect`, plus `Send` to the owner or a child by name, and `Go(child)`.
- `View` is `title`, `listed`, `ui`, `blocks` (keyed: a Typst block that only grew is
  appended), `presence`, `agents` and `children`. A child is named by the plugin, and placed
  inline with `tau_sdk::child(name)` in its `ui`. An agent is set up when it's declared, and
  anew when its setup changes, before the commands of the update that changed it; commands
  for an agent not yet declared wait for it.
- `Sub` is `Timer { tag, at }`, `Watch(path)` and `Clock { every }`.
- A child may be `optional` (started only if its plugin is there). Children a session had
  before it used the SDK are taken up, when it's opened, by the declared child of the same
  plugin; any it doesn't declare are named `#<key>`, so they can still be told (`Send`) and
  closed (`Cmd::Close`).
- The model is saved whenever it changes, as its own fields with the children's keys beside
  them (`tau-sdk-children`), so what it saved reads as it did before; `keep` says whether
  there's anything to save yet. What was saved some other way is given to `migrate`.

`plugins/core/chat` and `plugins/extended/ask` are written this way.

## Getting there

Each step ships on its own, and nothing breaks at any of them.

1. **The SDK over today's protocol.** `tau-sdk` implements `App` on the current WIT world: it
   keeps the model, calls `view` after each `update`, compares the `View` with the last one,
   and emits today's effects for what changed (`Describe`, `Listed`, `Layout`, `Presence`,
   `Start`, `Grant`, `Agent(Create)`, `Wake`, …), with `save()` writing the model. No host
   change. Port Tutor first (the most state kept by hand), then calendar, then chat.
2. **The new world in the host.** `wit/app.wit`: `init`, `update`, `view`, `subscriptions`,
   `model`, and the manifest. tau compares views, keeps children, agents and subscriptions in
   step, routes commands up the tree. Today's world runs beside it, through a shim: an old
   plugin is an `App` whose `update` calls its `handle` and whose `view` is assembled from its
   effects.
3. **The manager as an App**, its manager-only effects becoming its view and root commands.
4. **Protocol 2.0**: today's effects that have a place in `View`, `Sub` or the manifest
   are gone from the wire; the shim keeps old plugins running for as long as it's kept.

## Open questions

- **Props or messages.** `Child.props` is continual (the owner's view says it); some of what
  owners tell children is a one-off (an opener's input). Is a one-off a prop that changes once,
  or still a `Send`?
- **What an owner may read of a child.** `Msg::Child` gives the owner its children's
  declarations. Should an owner ever see a child's model (the inspector would like to)? Only
  with `Grant::Inspect`, probably.
- **Editors.** Fields and editors keep their text in tau (uncontrolled), with `Edit`,
  `SetField`, `Select` as commands and `Edited`/`Selected` as messages, because undo, IME and
  selection live there. Marks (highlighting) could be declarative, in the view, keyed and
  versioned; are they?
- **Agents' conversations.** The agent's transcript is kept by tau (`agent` in the saved
  session), not in the plugin's model. Does it stay so, or join the model?
- **Flags.** `Flags` holds how it was instanced (`How::Session`, `How::Inline`, `How::Unplaced`,
  `How::Command { id, sessions }`, `How::Opener { input }`), its props to begin with, and its
  grants. Is `How` worth telling at all, or should a plugin see only its props and grants?
- **Purity's limits.** `Remember` is shared by every instance of a plugin: a small, explicit
  piece of state outside any model. Is it the only one?

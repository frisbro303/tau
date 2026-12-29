# tau's plugin protocol

`crates/protocol`, `wit/app.wit`. There's one kind of plugin. It's written the Elm way: it
keeps a model, updates it with what happens, and says how it is, whole, as a `View`. Tau makes
the world match the view, and does the one-off `Cmd`s it asks for. A plugin is refused only when
its major version differs from tau's (`PROTOCOL`, now 1.0). What it shows, if anything, is up to it. Plugins give
commands (`cards.add`) and use one another's, tau's own among them; an agent's tools are
commands. Its manifest can give commands and skills as well as sessions, or only those.

![tau, across the crates](docs/architecture.png)

In tau, every instance is in the tree (`crates/host/src/tree`), which makes the world match its
view and does what it asks for; what's for the screen, the tree hands to the app, which draws
them all in one window (`crates/app/src/screen`).

## The world

```wit
world app {
  export manifest: func() -> string;                    // a Manifest
  export init: func(given: string, now: u64) -> string; // Flags in, a Step out
  export update: func(msg: string, now: u64) -> string; // a Msg in, a Step out
  export save: func() -> option<string>;                // JSON of what's kept of it
}
```

Everything crosses as JSON of `tau-protocol`'s types. A `Step` is what an instance answers:

```rust
struct Step { cmds: Vec<Cmd>, view: Option<View> }   // view: None, as it was
```

Plugins are written against `tau-sdk` (`crates/sdk`), and `tau_sdk::app!(MyApp)` makes the world:

```rust
trait App {
    type Saved: Serialize + DeserializeOwned;           // what it keeps
    fn manifest() -> Manifest;
    fn init(started: Started<Self::Saved>) -> (Self, Vec<Cmd>);
    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd>;
    fn view(&self) -> View;
    fn save(&self) -> Option<Self::Saved>;
}
struct Started<S> { props: Value, resident: bool, saved: Option<S> }
```

The runtime reads what was saved as `Saved`: a save that no longer reads starts it as new.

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
}
```

Tau compares each view with the last:

- **Blocks** are drawn where `ui` has `Node::Blocks`. A `Shown` with no node is as it was; one
  left out is gone.
- **Children** are named by their owner. Tau starts those new (`plugin`, or the saved
  `session`), closes those gone, and tells a child its `props` (`Flags.props`, then
  `Msg::Props`) as they change. It's drawn where the owner's `ui` has `Node::Child { id }`. A
  child `optional` is started only if its plugin is there; one that can't be started is told
  `Msg::Ended`.
- **Presence** and **title** are read by the manager. What's pressed in its status as `do:<action>` is done by it, as its actions are (`Message::Do`).

Agents aren't the view's, or tau's: they're the `agent` plugin's (see Commands). An app of the
SDK's says which it has (`App::agents`), and the SDK sets each up (`agent.setup`) when it's
declared, and anew when its setup changes, before the commands of the update that changed it;
one no longer declared is cancelled. Why one couldn't be set up comes as its error.

Closed, an instance is told `Closing`, and every plugin it may have used is told `Left`: what
they do for it stops. It's let go of once it's answered, and they're doing nothing for it.

## Node: what's drawn

A low-level kit, close to what gpui itself offers, so a plugin (or a model writing one) can
draw what it likes: boxes styled as CSS styles them, text with runs of its own look, images,
and a canvas of shapes. The types are in `crates/protocol/src/{ui,style,draw}.rs`, and they're
drawn by `crates/app/src/{nodes,style,draw,events}.rs`.

```rust
div().row().gap(8).pad(12, 8).fill(Color::Surface).round(6).press("open")
    .child(text("name").bold())
    .child(rich([span("see "), span("this").underline().press("this")]))
    .child(Node::Clock { since })
```

### Sizes and colours

- A `Length` is `Rem(f32)`, `Px(f32)`, `Percent(f32)` or `Auto`. A rem is tau's reference size,
  `REFERENCE` (the body text, 14) times the user's zoom, so all of tau scales together. `Px` is
  zoomed too; `Percent` is of the box it's in. The builders (`width(520)`, `gap(8)`) take
  unzoomed pixels and store rems.
- A `Paint` is `Theme(Color)` (`Color::Accent`, `Color::Failed`, …), which looks right in every
  theme, or `Rgba(0xRRGGBBAA)`. Prefer the theme's.

### Div and Style

`Div { id, style, hover, active, press, on, children }`. Its `Style` has every field optional:

- layout: `display` (`Flex`, `Grid { columns }`, `None`), `direction`, `wrap`, `align`,
  `align_self`, `justify`, `gap`, `padding`, `margin`, `width`, `height`, `min_*`/`max_*`,
  `grow`, `shrink`, `basis`, `aspect`, `position` (`Absolute` floats it over the rest, at
  `inset`), `overflow_x`/`overflow_y` (`Hidden`, or `Scroll`: it scrolls, and keeps where it is
  by its `id`; or `Bottom`, down only: it scrolls, shown first at its end, and kept there as
  it grows while it's there; or `Latest`, down only: shown first at the start of its last child,
  and again whenever a child is added, but not followed as that grows);
  `raised` (drawn over all else, what comes after it too: a card over the next block; in the blocks, moved up to be seen whole rather than run off the bottom of the view: with an `id`, once, as it first shows, and again only if it grows past the view);
- look: `background` (a paint, or `Linear { angle, from, to }`), `border` (widths per side,
  colour, `dashed`), `radius` (corners, in rems), `shadows`, `opacity`, `cursor`;
- text, inherited by what's in it: `color`, `size`, `weight`, `italic`, `font` (`Ui`, `Mono`,
  `Named`), `leading`, `text_align`, `underline`, `strike`, `truncate`, `nowrap`, `lines`.

`hover` and `active` are styles laid over it while it's hovered or pressed. A box is a column
unless it's a `row`; in a row, what doesn't grow keeps its size and what grows shares the rest.
The builders (`row`, `gap`, `pad`, `grow`, `width`, `center`, `fill`, `border`, `rule`, `round`,
`shadow`, `float`, `color`, `size`, `bold`, `mono`, `hovered`, `pressing`) set these; `style(|s|
…)` sets any.

### What else is drawn

- `Text { text, style }`: one run of text. `Rich { style, spans }`: a paragraph of `Span`s, each
  with its own `color`, `background`, `weight`, `font`, `italic`, `underline`, `strike`, and a
  `press` of its own.
- `Image { style, source, fit }`: `Source::Path` (`~/` is home) or `Source::Bytes { format,
  base64 }` (png, jpeg, webp, gif, svg, bmp), fitted as `Contain`, `Cover`, `Fill`, `ScaleDown`
  or `None`.
- `Canvas { style, view, shapes, press, on }`: `Rect`, `Circle`, `Path` (`Move`, `Line`, `Quad`,
  `Cubic` segments, `closed`) with a `fill` and a `stroke`, and `Text` at a point (its baseline,
  `anchor`ed at its start, middle or end). With a `view` box, shapes are in its units, fitted to
  the canvas and centred, and the canvas takes the view's aspect unless it has a height; with
  none, they're in zoomed pixels.
- `Typst { source, whole }`: typeset, in the theme's colors as `tau-theme.accent`, `tau-theme.passed` and
  so on. It can show pictures and PDF pages by their full path: `image("/a/paper.pdf", page: 4)`. A reply (not `whole`) is shown as far as it compiles while it's written.
- `Pdf { path, page }`: a page of a PDF (from 1), filling its box, which should have the page's
  aspect. Drawn at a few sizes and scaled between them, so a page that's zoomed is never blank
  and turns sharp once it's drawn at its new size.
- `Preview { field, root }`: the Typst document written in the field `field`, every page, one under
  another, typeset as it's written and as wide as it's given (the pages last typeset stay while
  what's written doesn't compile, why under them). With `root`, it's compiled in the project that
  folder is in, so what it imports and shows is found.
- `Graph`: dots, lines between them and areas around them, fitted by tau to the room there is;
  the user pans by dragging and zooms by scrolling; a dot with a `press` is told as `Pressed`.
  The plugin can mark a dot `selected`, an `area`, `frame` one, and zoom by steps (`zooms`) or
  fit again (`fits`).
- `Clock { since }`: the time since then, ticking. `Field { id, placeholder }`: a line to type
  in. `Child { id }` and `Blocks { empty }`: where a child and the transcript go.
- `Editor`: text to write, many lines, in a column like a page's (`width`, `page`, `font`,
  `size`, `leading`). Its changes are told as they happen (`Edited { from, to, text }`, byte
  offsets of the text as it was), and its selection (`Selected`); its plugin changes part of it
  with `Edit`, all of it with `SetField`, moves the selection with `Select`, and says how it
  looks with `Mark`: parts styled, hidden, shown as something else, or typeset by Typst; what's
  likely typed next (`Ghost`), grey at the cursor; a `Note`, styled, its text said while the
  cursor's in it (what's wrong there); and `Choices`, a list under its place, one `picked`. The
  keys it lists in `keys` are told as `Key { field, key: Shortcut }` instead of doing what
  they'd do (`cmd-click`, a click with ⌘ held, once the cursor's there). With `language` the
  app colours its syntax; `code` sets it as code.

### Events

As the mouse rests on a word in an editor or in a link round code in typeset text, its instance
is asked what it is (`Msg::Peek { asked, on }`: `Field { id, at, word }`, or `Link { url, word,
column }`); it answers with `Cmd::Peek { asked, typst }`, shown in a box under the word, or
nothing.

A `Div` is told `Pressed(press)` when it's clicked, and a span with a `press` likewise. A `Div`
or `Canvas` says what else it's told in `on`, each a tag:

- `double`, `secondary` (the other button), `hover` (`Enter`, `Leave`), `drag` (`Down`, `Move`
  while held, wherever the pointer goes, `Up`), `wheel` (`Wheel { dx, dy }`, and the scroll
  isn't passed on), `pan` (`Pan { dx }`: the sideways part of a scroll, as a share of its
  width; what scrolls up and down still does, with the rest): told as `Msg::Pointer { tag, what, x, y }`, from its top left in rems, or
  in a canvas's view-box units. A canvas's `press` is told so too, as `Press`.
- `keys`: pressed, it's focused (as is one named by `FocusField(id)`), and its keys are told
  as `Key { field: Some(tag), key }` (⌃ and a letter as `Shortcut("ctrl-k")`, ⌘Z and ⌘⇧Z as
  `Shortcut("cmd-z")` and `Shortcut("cmd-shift-z")`).
- `drop`: files dropped on it, told as `Dropped { tag, paths }`.

## Cmd: what it asks for

What isn't a part of how it is: `Send { to, body }` (to its owner, or a child by name), the
fields' (`SetField`, `FocusField`, and an editor's `Edit`, `Select` and `Mark`), `Scroll` (the
transcript), `Reveal { block, at }` (the point `at` of the way down a block, 0 its top and 1 its bottom, brought into view: if it's near an edge of the view or out of it, the transcript's scrolled to put it a third of the way down) and `ScrollIn { id, to }` (a box that scrolls), `Copy`, `Clock` (the time, and the local zone),
`Wake { after, tag }`, `Start` (a session), commands (`Use`, `UseWithin`, `Stop`, `Reply`, and for
those that use its own, `Tell`, `Doing`, `Keep`: see below), the
user asked (`Ask`, `Unask`), and `Save`; and the manager's `Manage(Request)`. What answers,
answers as a `Msg`. A line set as it was before what's been typed in it since keeps what's typed.

`Ask { tag, question, detail, choices }` puts a question in tau's strip, at the bottom of the
window above the status bar (where the manager's `Node::Questions` is), where it stays, whichever session is shown, till it's answered (`Msg::Answered { tag,
choice }`, `None` if it went away unanswered) or taken back (`Unask(tag)`). It's how a plugin
asks the user to approve what its agent wants to do.

`Save` saves it: tau calls `save`, and keeps that as `"saved"`, beside what's tau's (its plugin,
its description, whether it's `owned` and `listed`, what the plugins it uses keep for it,
`"kept"`, and its children's sessions by name, `"children"`). A plugin that saves nothing
after it saved something starts a new session; the old one stays.

## Msg: what happens

Input (`Key`, `Typed`, `Entered`, `Edited`, `Selected`, `Pressed`, `Pointer`, `Dropped`), its agents
(`Agent(id, Heard)`), what the mouse rests on (`Peek`), the tree (`Owner(Message)`, `Child { id, body }`, `Ended`, `Props`),
commands (`Reply` to one it used; `Used` for one of its own, `Stopped` when that's given up on,
`Left` when one that used it closes, `Kept` what it kept for one, given back), `Answered`, `FilesChanged` (an agent or a command changed
files), `Woke`, `Clock`, `Failed`, and `Closing`. The manager's own:
`Open`, `Sessions`, `Entries`, `Plugins`, `Start`.

## Flags: what it starts with

`Flags { saved, props, resident }`: what it saved (JSON, as `save` gave it), its `props` from its
owner, and whether it's `resident`, the instance a plugin's commands are told (see Commands).

## Commands

A command is a plugin's, known as `<plugin>.<name>`, and to models as the tool
`<plugin>_<name>`. A plugin uses one with `Cmd::Use { call, command, input }`, numbering its
calls itself (with the SDK, `tau_sdk::tasks` does): it's told `Msg::Reply { call, part }`, as many
`Part::Data(value)` as the command says before it's done, then `Part::Done(Ok(value))` or
`Err(error)`. `Stop(call)` gives up on one. A plugin may use only the commands its manifest lists
in `uses` (`files.read`, or `files.*` for all a plugin's); others are refused at once (with the
SDK's `strict` feature, which tau's plugins turn on for their tests, using one panics first, so
a plugin's tests find it).

An error (`tau_protocol::Error`) is what it is, for its caller to act on, and what's said of it,
for people and models: `{ kind, message }`. Its `kind` is `failed` (asking again may go
otherwise), `invalid` (what it was given can't be read), `refused` (the caller's manifest doesn't
list it), `no_command`, `unavailable` (what it needs isn't there: a model, a key, a server),
`not_found` (what it's about isn't there: a file, a job), `out_of_step` (what it has isn't as
the caller thinks: it's to send it all again) or `stopped` (given up on). Refused, no command and
unavailable are `lasting()`: asking again comes to the same.

Every command tau's plugins give is typed, in `tau_protocol::calls`: what it's given is a type
of its own (`calls::files::Read`), which says what it says (`Said`) and what it does past that
(`ASKS`, `CHANGES`, `DRY`, `GIVEN`: the flags below). Its manifest entry is made from the type:
`tau_sdk::tool::<files::Read>()` for a command agents may use (a `Tool`: what it says is `Told
{ text, image, diff }`, what its model's told), `tau_sdk::command::<lsp::Hover>()` for one only
plugins may. The type's doc comment is the command's description, its fields' are theirs, and
its input's JSON Schema is made by `schemars`, so the schema a model's given is what the plugin
reads. A caller uses one with `tasks::call(…).await`, or `tau_sdk::send(…)` when what comes of it
is told otherwise (an agent's `run`); one that says what it does as it goes (`Streams`, its
`Part`s) with `tasks::stream(…)`. Its plugin reads it with `Call::read`, and answers it with
`answer_call`, or `tau_sdk::reply::<C>`; a part, with `tasks::data::<C>`. A plugin the user
writes types its own commands the same way.

A tool call an agent makes says which command it is: `Heard::ToolCall { id, name, command,
input, summary }` (`command` in full, none for the agent's own `skill` and `describe`; `input`
as the model gave it, for the caller to read typed), and `Heard::ToolResult { id, output,
error, image }`; a call it asks about, `Heard::Asks { call, name, command, input, always }`.

A plugin's own commands are in its manifest's `provides`. They're told one instance of it,
started the first time one is used (`resident`; it's not a session), and kept:
`Msg::Used { call, command: <name>, input, caller, given }`, `caller` the instance that used it
(what a plugin keeps for each, jobs or agents, is theirs), `given` what a command that's given it
is given (below). It answers with `Reply`s of `call` whenever
it's ready, the last `Done`, and is told `Stopped(call)` if that's given up on and `Left(caller)`
when the caller closes. A wasm plugin restarted (a call took too long) or failed answers each
call it hadn't with why. Its calls are answered one after another: what takes long is best
answered later. With the SDK, a task does so (`tau_sdk::tasks`): `answer(call, async { … })`,
where `call(…).await` (untyped, `uses`) waits for a command without holding the plugin up,
`stream(…)` hears one's parts as they come, read, `sleep(ms).await` waits a while, and
`yield_now().await` lets other calls through a long computation; `spawn(work, then)` gives the
app what a task comes to, `tell(…)` hands it something on the way, and dropping a task's handle
stops it, and what it was using. In a plugin built into tau, `blocking(…).await` does work on a
thread of its own, told to stop with its task (`answer_blocking`, a call answered so), and a
`channel()` carries what threads send to a task (`each`: each item handed the app as it comes). An app says how its editors' text looks (`marks`) and
the files it keeps beside its save (`save_files`) as it says its view: the SDK tells what
changed, whatever changed it. It may use the commands it lists itself, and, while it answers a call,
those its caller may, as the caller (`UseWithin { within, call, command, input }`: how an
agent's tools are used). It may ask for a session (`Start`), of itself, say, to show what was
asked for. For a caller, it can say what it's doing (`Doing { caller, doing }`: `Busy`, closing
asks again; `Working`, shown so; or `Nothing`), and keep what's saved with the caller's session
(`Keep { caller, value }`, given back as `Msg::Kept` when that's resumed); one built into tau can
tell its caller anything (`Tell { caller, msg }`).

A command's flags, in the manifest: `asks` (an agent's call of it waits for the user, even
where others run without asking: `Heard::Asks` says `always`), `changes` (once it's done, the
other instances are told `FilesChanged`), `dry` (given `"dry": true`, it changes nothing, and
says what it would: a `diff`), `given` (each use is given, with `Msg::Used`, `Given { commands,
skills }`: the commands its caller may use but its own plugin's, by their full names, and every
skill there is), and `hidden` (for plugins only: no agent has it as a tool; `command::<C>()`
sets it, `tool::<C>()` doesn't).

Tau's own plugins are written in Rust, built in, and trusted, and run as any other does
(`plugins/native`): they're apps of the SDK's, which can do long work on threads of their own,
heard through tasks (`blocking`, `channel`: the agents' threads say what they hear, and use their
tools, so). Only a wasm plugin can be installed.

- `files`: `read` (by lines; `whole`, or `bytes` in base64; a picture, seen), `write` (`append`,
  folders made), `edit` (exact replacements), `list` (hidden). `~/` is the user's home; what
  isn't there is `not_found`.
- `shell`: `bash` (a command, or one left `background` as a job: the caller's `Busy` while its
  jobs run), `jobs` (`list`, `output`, `kill`, `wait`), `watch` (hidden, streamed: the jobs as
  they change, `Vec<JobShown>`), `complete` (hidden: what finishes a line).
- `web`: `fetch` (a page, as text).
- `typst`: `check` (what Typst finds wrong in a source) and `complete` (`Offered`), both hidden.
- `agent`: `setup` (`given`: the commands its caller may use are its tools), `run` (done when
  the turn is: its tools are used within it, as the caller, with `tasks::uses_within`, and
  stopped with it), `cancel`, `steer`, `withdraw`,
  `model`, `clear`, `allow`, `refuse`, each for one of the caller's agents (`agent` in the input);
  and `ask` (hidden: a model asked once, with no agent).
  What they say is told the caller (`Msg::Agent(id, Heard)`); a turn is `Working`; the main
  agent's conversation is kept.
- `ghost`: `complete` (hidden: the rest of the line at the cursor in code, as a small model would
  go on, asked with `agent.ask`; the editor shows it grey, as a `Look::Ghost` mark).
- `lsp`: language servers, each command hidden, the servers its own. An editor sends its text
  as it's typed (`edit`: the whole, or what changed since the version it has, else it's out of
  step; `close`), and asks what's wrong in it (`problems`, answered once that's changed since
  `after`), what could be typed (`complete`) and where something's made (`definition`); what a
  word is, as Typst, in a file (`hover`) or in a link round code (`peek`: `calls::lsp::CODE`,
  a file's line, or `WORD`, code with no file, looked for near the files the caller gives, and
  nothing if it gives none), `settled` unless the server's still reading the project; the SDK's
  `Peeks` keeps what's settled.


## Installing

A plugin the user adds is asked about in tau's strip, with what it uses: once it's installed,
it uses those freely. The user can allow its rebuilds too, or each rebuild is asked about
again. The plugins tau ships are installed with it.

## The manifest

Read once from each build, once it's allowed: `name`, `protocol`, `entries` (in ⌘⇧P, on their
`keys`: run, a new instance with `{"command": id}` as its props, or with `one`, the session of it
open or saved last; with `background`, that one session runs from when tau starts, out of sight
till it's gone to, and closing it only hides it again; with `passing`, its session is a view
that isn't kept: ⌥Tab goes to it while it's open, but ⌘P doesn't find it and a relaunch doesn't
reopen it), `provides` and `uses` (its commands, and those it uses: see Commands), and `skills`.

- **Skills** are instructions for a kind of task: listed for every agent, read with the `skill` tool. An agent's setup can name skills it always follows (`skills`): their text is put in its
  instructions instead (the reader's models follow Cards' `flashcards`, how cards are written).

Any instance may ask for a session of a plugin with `Cmd::Start { plugin, props, show }`
(`tau_sdk::start(&props, show)`): the manager opens it beside the one shown, and with `show`,
goes to it. A plugin's props are typed (`calls::Props`: `editor::Opened`, `reader::Opened`,
`chat::Opened`), read with `Props::read`. Their `at` is where in it: one opened with the same
props but for `at` is the same session, gone there (told the props as `Props`). Of a plugin with
one session, while it has it, that one is given the props instead, where it is: a command hands
its session what was asked so.

## The manager

The window is tau's manager, an `App` like any other (`crates/host/src/tree/manager.rs`), at the
root of the tree. Its children are the sessions, its `ui` shows the one in front, and it's told
of every session (`Msg::Open`). It asks tau (`Cmd::Manage`) for what only it may: `Sessions`,
`Entries`, `Plugins`, `ReloadPlugins`, `Restart` and `Reload`.

## Open to what the user builds

tau ships chat, the editor, the reader and cards, but the protocol isn't cut to what they use: it's
for the plugins the user writes too. What a plugin may want (sessions that run in the background,
commands and skills, children, its own UI) stays, used by a shipped plugin or not.

## No migrations

While tau is young, when what's saved changes shape, the saves are rewritten once, by
`script/migrate` (which backs them up first); tau reads only the shape it writes.

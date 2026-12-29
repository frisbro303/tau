use serde::{Deserialize, Serialize};

use crate::*;

/// What an instance asks for: what isn't a part of how it is (its `View`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Cmd {
    Send {
        to: To,
        body: Message,
    },
    /// The manager's.
    Manage(Request),
    SetField {
        id: String,
        text: String,
    },
    /// What's typed goes to the field `id`. Each instance has one field that takes what's typed:
    /// the one last asked for so, or else the one that last came into its layout, or else its
    /// first; when that one leaves the layout, the one that had it before takes it back.
    FocusField(String),
    /// `from..to` of an editor's text replaced with `text`: it can be undone, and isn't told back.
    Edit {
        id: String,
        from: usize,
        to: usize,
        text: String,
    },
    /// What's selected in an editor (an empty range: where the cursor is), told back as `Selected`.
    Select {
        id: String,
        from: usize,
        to: usize,
    },
    /// What's said of what the mouse rests on, as `Msg::Peek` of `asked` asked: Typst, or nothing.
    Peek {
        asked: u64,
        typst: Option<String>,
    },
    /// How an editor's text looks: all of it, anew.
    Mark {
        id: String,
        marks: Vec<Mark>,
    },
    Scroll(Scroll),
    Reveal {
        block: BlockId,
        at: f32,
    },
    ScrollIn {
        id: String,
        to: Scroll,
    },
    Copy(String),
    /// A plugin's command, `<plugin>.<name>` (`shell.bash`, `cards.add`), used with `input`:
    /// what it says comes back as `Reply`s of `call` (a number of the instance's own), the last
    /// one `Part::Done`. One its manifest doesn't list in `uses` is refused.
    Use {
        call: u64,
        command: String,
        input: serde_json::Value,
    },
    /// A command used as the caller of `within`, a call to one of its own commands still going
    /// on: as that caller may, and for it (the agent uses its tools so). Answered as a `Use` is.
    UseWithin {
        within: u64,
        call: u64,
        command: String,
        input: serde_json::Value,
    },
    /// A `Use` of its own given up on: what it was doing is stopped, and it's answered no more.
    Stop(u64),
    /// `msg`, told `caller`, an instance that's used one of its commands: only a plugin built into
    /// tau may (the agent tells its caller what its agents say so).
    Tell {
        caller: u64,
        msg: Box<Msg>,
    },
    /// What it's doing for `caller`, which shows on the caller's session: from now on, till it
    /// says otherwise.
    Doing {
        caller: u64,
        doing: Doing,
    },
    /// `value`, what it keeps for `caller`, saved with the caller's session (in place of what it
    /// kept before), and given back (`Msg::Kept`) when that's resumed.
    Keep {
        caller: u64,
        value: serde_json::Value,
    },
    /// What a plugin says to a `Used` of one of its commands: as many `Part::Data` as it likes,
    /// then `Part::Done`.
    Reply {
        call: u64,
        part: Part,
    },
    /// A question for the user, in tau's strip at the bottom of the window, with what's to be
    /// seen to answer it, if anything: told `Answered`.
    Ask {
        tag: u64,
        question: String,
        #[serde(default)]
        detail: Option<Box<Node>>,
        choices: Vec<String>,
    },
    /// An `Ask` of its own taken back, answered some other way: it's told nothing of it.
    Unask(u64),
    /// The time, told as `Clock`.
    Clock,
    /// The computer's time zone, told as `Zone`.
    Zone,
    /// Told `Woke(tag)` after `after` milliseconds.
    Wake {
        after: u64,
        tag: String,
    },
    /// It's saved, as `save` has it.
    Save,
    /// A session of `plugin` opened, given `props` (typed: `calls::Props`), beside the one
    /// shown; with `show`, gone to.
    Start {
        plugin: String,
        props: serde_json::Value,
        show: bool,
    },
}

/// A part of what a command says: what it has so far, or the end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Part {
    Data(serde_json::Value),
    Done(Result<serde_json::Value, crate::Error>),
}

/// Who a message goes to: its owner, or one it owns, by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum To {
    Owner,
    Child(String),
}

/// What the manager asks of tau.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Every instance takes up its plugin's newest build, once it's idle: told as `Plugins`.
    ReloadPlugins,
    /// What's saved, told as `Sessions`.
    Sessions,
    /// What the plugins put in ⌘⇧P, told as `Entries`.
    Entries,
    /// The plugins, what they give, and what's wrong with them, told as `Plugins`.
    Plugins,
    /// Relaunched now, the sessions `open` (the one shown first) reopened.
    Restart(Vec<String>),
    /// A session's plugin taken up anew from its file, now.
    Reload(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Setup {
    pub instructions: String,
    /// The commands it may use as tools, of those its instance's plugin uses: all of them, if
    /// none's said.
    pub tools: Option<Vec<String>>,
    /// Each call waits for the plugin's `agent.allow` or `agent.refuse` (`Heard::Asks`).
    pub approve: bool,
    /// Skills (a plugin's, by name) it follows always: their text is put in its instructions,
    /// so it needn't read them.
    #[serde(default)]
    pub skills: Vec<String>,
}

/// What a plugin's doing for one that uses it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Doing {
    #[default]
    Nothing,
    /// Something goes on that closing would stop (a background job): it's asked again.
    Busy,
    /// It's working (an agent's turn): shown so, and it's busy.
    Working,
}

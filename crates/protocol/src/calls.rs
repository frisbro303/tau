//! The commands tau's own plugins give other plugins, typed: what each is given, and what it
//! says. A caller uses one with `tau_sdk::tasks::call`, its plugin reads it with [`Call::read`];
//! on the wire, each is its JSON. Why one fails, where a caller can act on it, is a [`Failure`].

use std::fmt::Display;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A command, as what it's given: its name, and what it says.
pub trait Call: Serialize + DeserializeOwned {
    const COMMAND: &'static str;
    type Said: Serialize + DeserializeOwned;

    /// What a use of it was given, read.
    fn read(input: Value) -> Result<Self, String> {
        serde_json::from_value(input).map_err(|why| format!("`{}` was given what it can't read: {why}", Self::COMMAND))
    }
}

/// Why a call failed, where its caller can act on it: at the start of its error, as `[tag]`.
/// Each says asking again won't help.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The caller may not use it: its manifest doesn't list it.
    Refused,
    /// There's no such command: its plugin isn't there, or has no command of that name.
    NoCommand,
    /// What it needs isn't there: a model, a key, a server.
    Unavailable,
}

impl Failure {
    const ALL: [Failure; 3] = [Failure::Refused, Failure::NoCommand, Failure::Unavailable];

    fn tag(self) -> &'static str {
        match self {
            Failure::Refused => "[refused] ",
            Failure::NoCommand => "[no command] ",
            Failure::Unavailable => "[unavailable] ",
        }
    }

    /// `why` it failed, as this.
    pub fn say(self, why: impl Display) -> String {
        format!("{}{why}", self.tag())
    }

    /// What failed with `why` failed as, if it says.
    pub fn of(why: &str) -> Option<Failure> {
        Self::ALL.into_iter().find(|failure| why.starts_with(failure.tag()))
    }
}

/// There's no command `command` of `plugin`'s.
pub fn no_command(plugin: &str, command: &str) -> String {
    Failure::NoCommand.say(format!("there's no command `{plugin}.{command}`"))
}

pub mod agent {
    use super::*;

    /// A model asked once, with no agent: its reply's text; with `line`, its first line.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Ask {
        pub model: String,
        #[serde(default)]
        pub instructions: String,
        pub prompt: String,
        #[serde(default)]
        pub line: bool,
    }

    impl Call for Ask {
        const COMMAND: &'static str = "agent.ask";
        type Said = String;
    }
}

pub mod ghost {
    use super::*;

    /// The rest of the line at byte `at` of `text` (of the file `path`), as a model would go on.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Complete {
        pub path: String,
        pub text: String,
        pub at: usize,
    }

    impl Call for Complete {
        const COMMAND: &'static str = "ghost.complete";
        type Said = String;
    }
}

pub mod lsp {
    use super::*;

    /// A file as it is in the caller's editor, to its language server, as of its `version`:
    /// its whole `text`, or the `changes` made to it since `base`, the version last sent. If
    /// what it has of the file isn't as of `base`, it's out of step, and says so: the whole
    /// text's to be sent again.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Edit {
        pub path: String,
        #[serde(default)]
        pub version: u64,
        #[serde(default)]
        pub text: Option<String>,
        #[serde(default)]
        pub base: u64,
        #[serde(default)]
        pub changes: Vec<Change>,
    }

    /// `from..to` of the text (bytes), as it was after the changes before, made `text`.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Change {
        pub from: usize,
        pub to: usize,
        pub text: String,
    }

    /// Why an edit's refused: what it has of the file isn't as of the edit's `base`.
    pub const OUT_OF_STEP: &str = "out of step: send the whole text";

    impl Call for Edit {
        const COMMAND: &'static str = "lsp.edit";
        type Said = ();
    }

    /// A file no longer in the caller's editor.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Close {
        pub path: String,
    }

    impl Call for Close {
        const COMMAND: &'static str = "lsp.close";
        type Said = ();
    }

    /// What's wrong in a file, once it's changed more than `after` times.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Problems {
        pub path: String,
        #[serde(default)]
        pub after: u64,
    }

    impl Call for Problems {
        const COMMAND: &'static str = "lsp.problems";
        type Said = Found;
    }

    /// What's wrong in a file, and how many times that's changed.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Found {
        pub changed: u64,
        pub problems: Vec<Problem>,
    }

    /// `from..to` of a file's text, in bytes.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Problem {
        pub from: usize,
        pub to: usize,
        pub error: bool,
        pub message: String,
    }

    /// What could be typed at byte `at` of a file whose text is `text`.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Complete {
        pub path: String,
        pub text: String,
        pub at: usize,
    }

    impl Call for Complete {
        const COMMAND: &'static str = "lsp.complete";
        type Said = Vec<Completion>;
    }

    /// What could be typed: `insert` put in from `from` (if the server says where it starts)
    /// to the cursor; what's typed is matched against `filter`.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Completion {
        pub label: String,
        pub insert: String,
        #[serde(default)]
        pub from: Option<usize>,
        #[serde(default)]
        pub detail: String,
        #[serde(default)]
        pub filter: String,
    }

    /// Where what's at byte `at` of a file whose text is `text` is made.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Definition {
        pub path: String,
        pub text: String,
        pub at: usize,
    }

    impl Call for Definition {
        const COMMAND: &'static str = "lsp.definition";
        type Said = Option<Place>;
    }

    /// A place in a file: `line` from 0, `character` in UTF-16 units along it.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Place {
        pub path: String,
        pub line: usize,
        pub character: usize,
    }

    /// What `word`, near `column` (characters, from 0) on `line` (from 1) of a file, is: Typst.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Hover {
        pub path: String,
        pub line: usize,
        #[serde(default)]
        pub column: usize,
        pub word: String,
    }

    impl Call for Hover {
        const COMMAND: &'static str = "lsp.hover";
        type Said = Option<Hovered>;
    }

    /// What a word is, as Typst; not `settled` if its server's still reading the project, and
    /// may say more if it's asked again.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Hovered {
        pub typst: String,
        #[serde(default)]
        pub settled: bool,
    }

    /// What `word` in a link round code is (`tau-code:<line>:<path>`, or `tau-word:<lang>` for
    /// code with no file, looked for in the projects of the files `near`): Typst.
    #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
    pub struct Peek {
        pub url: String,
        pub word: String,
        #[serde(default)]
        pub column: usize,
        #[serde(default)]
        pub near: Vec<String>,
    }

    impl Call for Peek {
        const COMMAND: &'static str = "lsp.peek";
        type Said = Option<Hovered>;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_what_it_is_and_is_known_again() {
        let why = Failure::Refused.say("it may not use `x.y`");
        assert_eq!(Failure::of(&why), Some(Failure::Refused));
        assert_eq!(Failure::of(&no_command("a", "b")), Some(Failure::NoCommand));
        assert_eq!(Failure::of("it broke"), None);
    }

    #[test]
    fn a_call_reads_what_it_is_given_and_says_what_it_cannot() {
        let asked = lsp::Problems::read(serde_json::json!({ "path": "/a.rs" })).unwrap();
        assert_eq!(asked, lsp::Problems { path: "/a.rs".into(), after: 0 });
        assert!(lsp::Complete::read(serde_json::json!({ "path": "/a.rs" })).unwrap_err().contains("lsp.complete"));
    }
}

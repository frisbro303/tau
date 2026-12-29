//! `shell`'s commands: commands run, in the foreground or as jobs.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Call;

/// Run a shell command in the home folder. stdout and stderr together; the end is kept if it's
/// long. Timeout 120s unless given. With background: true it returns at once with a job id,
/// its output going to a log: for servers, watchers and long builds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Bash {
    pub command: String,
    /// Seconds (not for background jobs)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u64>,
    /// Run as a background job
    #[serde(default)]
    pub background: bool,
}

impl Call for Bash {
    const COMMAND: &'static str = "shell.bash";
    /// What it printed; in the background, `{text, job}`.
    type Said = Value;
}

/// Background jobs: list them, read the end of one's output, kill one, or wait for one to end.
/// (`shown`: each as a list shows it; `watch`: that, again each time they change, till it's
/// stopped.)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Jobs {
    pub action: Action,
    /// The job, for output, kill and wait
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
}

impl Call for Jobs {
    const COMMAND: &'static str = "shell.jobs";
    /// Text; `shown` and `watch`, the jobs as a list shows them.
    type Said = Value;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    List,
    Output,
    Kill,
    Wait,
    Shown,
    Watch,
}

/// What finishes the last word of a command line: commands first, then files. Where the word
/// starts, and the choices.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Complete {
    pub line: String,
}

impl Call for Complete {
    const COMMAND: &'static str = "shell.complete";
    type Said = Completed;
}

/// The choices that finish a line's last word, which starts at byte `from`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Completed {
    pub from: usize,
    pub options: Vec<String>,
}

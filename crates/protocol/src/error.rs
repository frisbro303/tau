//! Why a call failed: what it is, for its caller to act on, and what's said of it, for people
//! and models.

use std::fmt;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// It went wrong: asking again may go otherwise.
    #[default]
    Failed,
    /// What it was given can't be read.
    Invalid,
    /// The caller may not use it: its manifest doesn't list it.
    Refused,
    /// There's no such command: its plugin isn't there, or has no command of that name.
    NoCommand,
    /// What it needs isn't there: a model, a key, a server.
    Unavailable,
    /// What it's about isn't there: a file, a job.
    NotFound,
    /// What it has isn't as the caller thinks: the caller's to send it all again.
    OutOfStep,
    /// It was given up on before it was done.
    Stopped,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    /// There's no command `command` of `plugin`'s.
    pub fn no_command(plugin: &str, command: &str) -> Self {
        Self::new(ErrorKind::NoCommand, format!("there's no command `{plugin}.{command}`"))
    }

    /// It was given up on.
    pub fn stopped() -> Self {
        Self::new(ErrorKind::Stopped, "stopped")
    }

    /// Whether asking again would come to the same: it may not, there's nothing to ask, or
    /// what it needs isn't there.
    pub fn lasting(&self) -> bool {
        matches!(self.kind, ErrorKind::Refused | ErrorKind::NoCommand | ErrorKind::Unavailable)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(ErrorKind::Failed, message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::new(ErrorKind::Failed, message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_says_what_it_is_on_the_wire_and_what_failed_is_the_default() {
        let refused = Error::new(ErrorKind::Refused, "it may not");
        assert_eq!(serde_json::to_value(&refused).unwrap(), serde_json::json!({ "kind": "refused", "message": "it may not" }));
        let read: Error = serde_json::from_value(serde_json::json!({ "kind": "failed", "message": "broke" })).unwrap();
        assert_eq!(read, Error::from("broke"));
        assert!(serde_json::from_value::<Error>(serde_json::json!({ "message": "broke" })).is_err(), "what it is is always said");
        assert!(refused.lasting() && !read.lasting() && Error::no_command("a", "b").lasting());
    }
}

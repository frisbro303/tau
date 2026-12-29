//! `chat`'s sessions: what one is opened with.

use serde::{Deserialize, Serialize};

use super::Props;

/// A chat opened by another: its title, what the model's to know with the first thing the user
/// says (a tutor's chat, say), and the model it's to be on (a family: "opus").
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Opened {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl Props for Opened {
    const PLUGIN: &'static str = "chat";
}

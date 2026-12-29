//! `web`'s command: what's on the internet.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Call, Told, Tool};

/// Fetch what's at a URL. A web page comes as its text, without its markup, cut if it's long;
/// with bytes: what's there exactly, in base64 (for a file, a picture, a PDF).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Fetch {
    pub url: String,
    #[serde(default)]
    pub bytes: bool,
}

impl Call for Fetch {
    const COMMAND: &'static str = "web.fetch";
    type Said = Told;
}

impl Tool for Fetch {}

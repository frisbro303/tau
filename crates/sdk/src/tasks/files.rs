//! Files, through tau's `files` plugin, waited for.

use serde_json::json;
use tau_protocol::Error;

use super::uses;

/// The text at `path`, whole.
pub async fn read(path: &str) -> Result<String, Error> {
    let said = uses("files.read", json!({ "path": path, "whole": true })).await?;
    said.as_str().map(str::to_string).ok_or_else(|| Error::from("not text"))
}

pub async fn write(path: &str, text: &str) -> Result<(), Error> {
    uses("files.write", json!({ "path": path, "content": text })).await.map(drop)
}

/// `text` put at the end of `path`, made if it isn't there.
pub async fn append(path: &str, text: &str) -> Result<(), Error> {
    uses("files.write", json!({ "path": path, "content": text, "append": true })).await.map(drop)
}

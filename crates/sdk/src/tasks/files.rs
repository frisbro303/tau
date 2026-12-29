//! Files, through tau's `files` plugin, waited for.

use tau_protocol::Error;
use tau_protocol::calls::files::{Read, Write};

use super::call;

/// The text at `path`, whole.
pub async fn read(path: &str) -> Result<String, Error> {
    Ok(call(Read { path: path.into(), whole: true, ..Read::default() }).await?.text)
}

pub async fn write(path: &str, text: &str) -> Result<(), Error> {
    call(Write { path: path.into(), content: text.into(), ..Write::default() }).await.map(drop)
}

/// `text` put at the end of `path`, made if it isn't there.
pub async fn append(path: &str, text: &str) -> Result<(), Error> {
    call(Write { path: path.into(), content: text.into(), append: true, ..Write::default() }).await.map(drop)
}

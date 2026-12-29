//! Plugins: WebAssembly of one kind (`wit/app.wit`), run as instances. What one shows, if
//! anything, is up to it; its manifest can give every agent tools and skills too.
//!
//! They're the `.wasm` files in `~/.tau/plugins/` (a plugin's name is its file's), and those tau
//! ships. Their commands and skills are read in the background as the first agent starts
//! ([`start`]), of those the user's allowed. Each is compiled once: the machine code's kept in
//! `~/.tau/cache/plugins/`, keyed by the file and the engine, so later starts only map it in.
//!
//! A plugin can do nothing but what that interface of ours has: tau links nothing else into
//! it, not even WASI. So it's built for `wasm32-unknown-unknown`, and tau makes a component
//! of it; one that wants anything more isn't loaded.
//!
//! A use of a command is told a fresh instance (`Msg::Used`), with a gigabyte of memory at most,
//! stopped when the user stops it or after [`TIMEOUT`]; it answers then (`Cmd::Reply`).

mod found;
mod instance;
mod provided;
mod wasm;

pub use found::found;
pub use found::{Available, SHIPPED, available, chat, entries, named, ours, renamed};
pub use instance::Sandboxed;
pub use provided::{Loaded, NATIVE, Provided, Run, Start, load, loaded, ready, reload, report, start};
pub use wasm::{Resident, TIMED_OUT, TIMEOUT, fingerprint, manifest};

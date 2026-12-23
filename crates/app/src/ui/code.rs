//! An editor's language server: its text sent as it's typed, what the server finds wrong in
//! it, and places in it as the server counts them (lines from 0, UTF-16 units along).

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use gpui::App;

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub range: Range<usize>,
    pub error: bool,
    pub message: String,
}

/// The file an editor showing `language` (its path) and `code` has a language server for.
pub fn served(language: Option<&str>, code: bool) -> Option<PathBuf> {
    let path = PathBuf::from(language.filter(|_| code)?);
    (path.is_absolute() || path.starts_with("~")).then_some(())?;
    tau_host::lsp::has_server(&path).then_some(path)
}

/// `text` as it is now in the editor of `path`, to its server: the latest of each file, in turn.
pub fn send(path: &Path, text: String) {
    static WORKER: OnceLock<Mutex<Sender<(PathBuf, String)>>> = OnceLock::new();
    let worker = WORKER.get_or_init(|| {
        let (send, heard) = channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok(first) = heard.recv() {
                let mut latest: HashMap<PathBuf, String> = HashMap::from([first]);
                latest.extend(heard.try_iter());
                for (path, text) in latest {
                    let _ = tau_host::lsp::edit(&path, &text);
                }
            }
        });
        Mutex::new(send)
    });
    let _ = worker.lock().unwrap_or_else(|e| e.into_inner()).send((path.to_path_buf(), text));
}

/// The windows drawn again as a server says what it found.
pub fn listen(cx: &mut App) {
    let (send, mut heard) = futures::channel::mpsc::unbounded::<()>();
    tau_host::lsp::on_diagnostics(move || {
        let _ = send.unbounded_send(());
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while heard.next().await.is_some() {
            while heard.try_recv().is_ok() {}
            if cx.update(|cx| cx.refresh_windows()).is_err() {
                break;
            }
        }
    })
    .detach();
}

/// What the server last said is wrong in `path`, in `text`: an empty range is the character at it.
pub fn problems(path: &Path, text: &str) -> Vec<Problem> {
    tau_host::lsp::diagnostics(path)
        .into_iter()
        .map(|found| {
            let from = offset(text, found.from.0, found.from.1);
            let mut to = offset(text, found.to.0, found.to.1).max(from);
            if to == from {
                to = text[from..].chars().next().filter(|c| *c != '\n').map_or(from, |c| from + c.len_utf8());
            }
            Problem { range: from..to, error: found.error, message: found.message }
        })
        .collect()
}

/// Where `line` (from 0) and `character` (UTF-16 units along it) are in `text`.
pub fn offset(text: &str, line: usize, character: usize) -> usize {
    let start = text.split_inclusive('\n').take(line).map(str::len).sum::<usize>().min(text.len());
    let row = text[start..].split('\n').next().unwrap_or_default();
    let mut units = 0;
    let within = row.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > character
    });
    start + within.map_or(row.len(), |(ix, _)| ix)
}

/// `at`'s line (from 0), and how far along it in characters and in UTF-16 units.
pub fn place(text: &str, at: usize) -> (usize, usize, usize) {
    let before = &text[..at.min(text.len())];
    let start = before.rfind('\n').map_or(0, |ix| ix + 1);
    let along = &before[start..];
    (before.matches('\n').count(), along.chars().count(), along.chars().map(char::len_utf16).sum())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_servers_place_is_found_in_the_text_and_back() {
        let text = "aé\nb😀c\n";
        assert_eq!(offset(text, 1, 3), 9);
        assert_eq!(place(text, 9), (1, 2, 3));
        assert_eq!(offset(text, 0, 99), 3);
        assert_eq!(offset(text, 9, 0), text.len());
        assert_eq!(place(text, 0), (0, 0, 0));
    }
}

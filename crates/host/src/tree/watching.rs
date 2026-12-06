//! The paths instances watch (`Sub::Watch`): what changes under one, once it's been quiet a
//! moment, is told.

use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use notify::Watcher as _;

use super::*;

const QUIET: Duration = Duration::from_millis(150);

/// A path watched; or that couldn't be, and its plugin's been told so.
pub(super) struct Watch {
    pub(super) path: String,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Tree {
    /// `path`, watched for it: if it can't be, why, to tell it.
    pub(super) fn watch(&mut self, at: Id, path: String) -> Option<Msg> {
        let failed = |tree: &mut Self, why: String| {
            if let Some(instance) = tree.instances.get_mut(&at) {
                instance.watches.push(Watch { path: path.clone(), _watcher: None });
            }
            Some(Msg::Failed(why))
        };
        let real = match self.may_use(at, &path) {
            Ok(real) => real,
            Err(why) => return failed(self, why),
        };
        let from = there(&real);
        let (send, changes) = std::sync::mpsc::channel::<()>();
        let inside = real.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event
                && event.paths.iter().any(|changed| changed.starts_with(&inside))
            {
                send.send(()).ok();
            }
        });
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(why) => return failed(self, format!("Couldn't watch {path}: {why}")),
        };
        if let Err(why) = watcher.watch(&from, notify::RecursiveMode::Recursive) {
            return failed(self, format!("Couldn't watch {path}: {why}"));
        }
        let inbox = self.inbox.clone();
        let told = path.clone();
        std::thread::spawn(move || {
            while changes.recv().is_ok() {
                loop {
                    match changes.recv_timeout(QUIET) {
                        Ok(()) => continue,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                if !inbox.send(Event::Changed(at, told.clone())) {
                    return;
                }
            }
        });
        let instance = self.instances.get_mut(&at)?;
        instance.watches.push(Watch { path, _watcher: Some(watcher) });
        None
    }
}

fn there(path: &Path) -> PathBuf {
    path.ancestors().find(|folder| folder.exists()).unwrap_or(Path::new("/")).to_path_buf()
}

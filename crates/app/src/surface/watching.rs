use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{Context, Window};
use notify::Watcher as _;
use tau_protocol::Msg;

use super::Surface;

const QUIET: Duration = Duration::from_millis(150);

/// A path watched; or that couldn't be, and its plugin's been told so.
pub(super) struct Watch {
    pub(super) path: String,
    _watcher: Option<notify::RecommendedWatcher>,
}

impl Surface {
    pub(super) fn watch(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) -> Option<Msg> {
        let failed = |this: &mut Self, why: String| {
            this.watches.push(Watch { path: path.clone(), _watcher: None });
            Some(Msg::Failed(why))
        };
        let real = match self.may_use(&path) {
            Ok(real) => real,
            Err(why) => return failed(self, why),
        };
        let from = there(&real);
        let (send, mut changes) = futures::channel::mpsc::unbounded::<()>();
        let inside = real.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            if let Ok(event) = event
                && event.paths.iter().any(|changed| changed.starts_with(&inside))
            {
                send.unbounded_send(()).ok();
            }
        });
        let mut watcher = match watcher {
            Ok(watcher) => watcher,
            Err(why) => return failed(self, format!("Couldn't watch {path}: {why}")),
        };
        if let Err(why) = watcher.watch(&from, notify::RecursiveMode::Recursive) {
            return failed(self, format!("Couldn't watch {path}: {why}"));
        }
        self.watches.push(Watch { path: path.clone(), _watcher: Some(watcher) });
        cx.spawn_in(window, async move |this, cx| {
            while changes.next().await.is_some() {
                loop {
                    cx.background_executor().timer(QUIET).await;
                    if changes.try_recv().is_err() {
                        break;
                    }
                    while changes.try_recv().is_ok() {}
                }
                let told = this.update_in(cx, |this, window, cx| {
                    if this.watches.iter().any(|watch| watch.path == path) && this.may_use(&path).is_ok() {
                        this.tell(Msg::Changed(path.clone()), window, cx);
                    }
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        None
    }
}

fn there(path: &Path) -> PathBuf {
    path.ancestors().find(|folder| folder.exists()).unwrap_or(Path::new("/")).to_path_buf()
}

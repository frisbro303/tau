use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{Context, Window};
use notify::Watcher as _;
use tau_protocol::Event;

use super::Surface;

const QUIET: Duration = Duration::from_millis(150);

pub(super) struct Watch {
    path: String,
    _watcher: notify::RecommendedWatcher,
}

impl Surface {
    pub(super) fn watch(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) -> Option<Event> {
        let real = match self.may_use(&path) {
            Ok(real) => real,
            Err(why) => return Some(Event::Failed(why)),
        };
        self.unwatch(&path);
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
            Err(why) => return Some(Event::Failed(format!("Couldn't watch {path}: {why}"))),
        };
        if let Err(why) = watcher.watch(&from, notify::RecursiveMode::Recursive) {
            return Some(Event::Failed(format!("Couldn't watch {path}: {why}")));
        }
        self.watches.push(Watch { path: path.clone(), _watcher: watcher });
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
                        this.tell(Event::Changed(path.clone()), window, cx);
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

    pub(super) fn unwatch(&mut self, path: &str) {
        self.watches.retain(|watch| watch.path != path);
    }
}

fn there(path: &Path) -> PathBuf {
    path.ancestors().find(|folder| folder.exists()).unwrap_or(Path::new("/")).to_path_buf()
}

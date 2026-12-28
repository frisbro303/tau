//! A Typst document as it's written, every page, typeset on a thread of its own: of the
//! versions of a document waiting, only the newest is typeset; till it's done, and if it
//! doesn't compile, the pages last typeset are shown.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

use super::Page;

/// How document `slot` looks: its pages as last typeset, and why the newest version didn't
/// compile, if it didn't.
#[derive(Clone, Default)]
pub struct Preview {
    pub pages: Vec<Page>,
    pub failed: Option<String>,
    pub waiting: bool,
}

#[derive(Default)]
struct Kept {
    done: u64,
    asked: u64,
    shown: Preview,
}

struct Job {
    slot: String,
    key: u64,
    source: String,
    root: Option<PathBuf>,
    width: f32,
    scale: f32,
}

fn kept() -> std::sync::MutexGuard<'static, HashMap<String, Kept>> {
    static KEPT: OnceLock<Mutex<HashMap<String, Kept>>> = OnceLock::new();
    KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}

/// Document `slot`, its source `source` (its project `root`, if it has one), every page
/// `width` pixels wide at `scale` pixels to a pixel.
pub fn preview(slot: &str, source: &str, root: Option<&str>, width: f32, scale: f32) -> Preview {
    let width = width.max(100.).round();
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (source, root, width as u32, (scale * 100.).round() as u32).hash(&mut h);
        h.finish()
    };
    let mut kept = kept();
    let it = kept.entry(slot.to_string()).or_default();
    if it.done != key && it.asked != key {
        it.asked = key;
        let job = Job { slot: slot.to_string(), key, source: source.to_string(), root: root.map(PathBuf::from), width, scale };
        sender().lock().unwrap_or_else(|e| e.into_inner()).send(job).ok();
    }
    Preview { waiting: it.done != key, ..it.shown.clone() }
}

/// Document `slot`'s pages let go.
pub fn forget(slot: &str) {
    kept().remove(slot);
}

fn sender() -> &'static Mutex<Sender<Job>> {
    static SEND: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    SEND.get_or_init(|| {
        let (send, receive) = channel::<Job>();
        std::thread::spawn(move || typesetter(receive));
        Mutex::new(send)
    })
}

fn typesetter(receive: Receiver<Job>) {
    let mut world = super::world::Doc::new();
    while let Ok(first) = receive.recv() {
        let mut newest: Vec<Job> = vec![first];
        while let Ok(job) = receive.try_recv() {
            match newest.iter_mut().find(|had| had.slot == job.slot) {
                Some(older) => *older = job,
                None => newest.push(job),
            }
        }
        for job in newest {
            let typeset = world.document(&job.source, job.root.clone()).and_then(|document| {
                let pages: Vec<Page> = document
                    .pages()
                    .iter()
                    .map(|page| {
                        let points = page.frame.size().x.to_pt().max(1.) as f32;
                        let zoom = job.width / points;
                        super::world::drawn(page, zoom, job.scale * zoom)
                    })
                    .collect();
                if pages.is_empty() { Err("nothing typeset".to_string()) } else { Ok(pages) }
            });
            if let Ok(pages) = &typeset {
                super::state().drawn.extend(pages.iter().flat_map(|page| page.images.iter().map(|(image, _)| image.clone())));
            }
            let mut kept = kept();
            let Some(it) = kept.get_mut(&job.slot) else { continue };
            it.done = job.key;
            match typeset {
                Ok(pages) => it.shown = Preview { pages, failed: None, waiting: false },
                Err(why) => it.shown.failed = Some(why),
            }
            drop(kept);
            super::woken();
        }
    }
}

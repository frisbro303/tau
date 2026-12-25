use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};

use super::world;

type Offered = Option<(usize, Vec<tau_protocol::Completion>)>;

enum Work {
    Check(Box<dyn FnOnce(Vec<tau_protocol::Problem>) + Send>),
    Complete(usize, Box<dyn FnOnce(Offered) + Send>),
}

struct Asked {
    key: u64,
    source: String,
    root: Option<std::path::PathBuf>,
    work: Work,
}

/// What Typst finds wrong in `source`, in the background: told to `done`, unless a newer one of
/// the same `key` is asked before it's begun.
pub fn check(key: u64, source: String, root: Option<std::path::PathBuf>, done: impl FnOnce(Vec<tau_protocol::Problem>) + Send + 'static) {
    checker(Asked { key, source, root, work: Work::Check(Box::new(done)) });
}

/// What Typst's language support offers to finish what's typed at `at` in `source`, in the
/// background: told to `done`, unless a newer one of the same `key` is asked before it's begun.
pub fn complete(key: u64, source: String, at: usize, root: Option<std::path::PathBuf>, done: impl FnOnce(Offered) + Send + 'static) {
    checker(Asked { key, source, root, work: Work::Complete(at, Box::new(done)) });
}

fn checker(asked: Asked) {
    static CHECKER: OnceLock<Mutex<Sender<Asked>>> = OnceLock::new();
    let checker = CHECKER.get_or_init(|| {
        let (send, receive) = channel::<Asked>();
        std::thread::spawn(move || {
            let mut world = world::Doc::new();
            let mut compiled: HashMap<u64, typst_layout::PagedDocument> = HashMap::new();
            let mut waiting: VecDeque<Asked> = VecDeque::new();
            let same = |a: &Asked, b: &Asked| {
                a.key == b.key && matches!((&a.work, &b.work), (Work::Check(_), Work::Check(_)) | (Work::Complete(..), Work::Complete(..)))
            };
            loop {
                if waiting.is_empty() {
                    let Ok(asked) = receive.recv() else { return };
                    waiting.push_back(asked);
                }
                while let Ok(newer) = receive.try_recv() {
                    match waiting.iter_mut().find(|asked| same(asked, &newer)) {
                        Some(older) => *older = newer,
                        None => waiting.push_back(newer),
                    }
                }
                let next = waiting.iter().position(|asked| matches!(asked.work, Work::Complete(..))).unwrap_or(0);
                let Some(Asked { key, source, root, work }) = waiting.remove(next) else { continue };
                match work {
                    Work::Check(done) => {
                        let (problems, document) = world.check(&source, root);
                        if let Some(document) = document {
                            compiled.insert(key, document);
                        }
                        done(problems);
                    }
                    Work::Complete(at, done) => done(world.complete(&source, at, root, compiled.get(&key))),
                }
            }
        });
        Mutex::new(send)
    });
    checker.lock().unwrap_or_else(|e| e.into_inner()).send(asked).ok();
}

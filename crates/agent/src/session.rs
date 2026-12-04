//! Saved conversations: one JSON file each, numbered, in a folder per project under
//! `~/.tau/sessions/`. What's in one is the caller's, but for its `title`. They hold all
//! that was said and what tools printed, so only the user can read them.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// A project's sessions.
pub struct Store {
    dir: PathBuf,
}

/// A saved session, as it's listed.
pub struct Info {
    pub id: u64,
    pub title: String,
    pub saved: SystemTime,
}

impl Store {
    /// The sessions of the project at `cwd`, if there's a home to keep them in.
    pub fn new(cwd: &Path) -> Option<Self> {
        std::env::home_dir().map(|home| Self::under(&home.join(".tau/sessions"), cwd))
    }

    /// Kept under `root`.
    pub fn under(root: &Path, cwd: &Path) -> Self {
        let name = cwd.to_string_lossy().trim_matches('/').replace('/', "-");
        Self { dir: root.join(if name.is_empty() { "root".into() } else { name }) }
    }

    fn path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn ids(&self) -> impl Iterator<Item = u64> {
        let entries = fs::read_dir(&self.dir).into_iter().flatten().flatten();
        entries.filter_map(|e| e.file_name().to_str()?.strip_suffix(".json")?.parse().ok())
    }

    /// A new session's number, claimed by an empty file: another window gets another.
    pub fn create(&self) -> io::Result<u64> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.dir)?;
        let mut id = self.ids().max().unwrap_or(0) + 1;
        loop {
            match private().create_new(true).open(self.path(id)) {
                Ok(_) => return Ok(id),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => id += 1,
                Err(e) => return Err(e),
            }
        }
    }

    /// Replace session `id`, whole or not at all.
    pub fn save(&self, id: u64, session: &Value) -> io::Result<()> {
        let new = self.dir.join(format!("{id}.new"));
        private().create(true).truncate(true).open(&new)?.write_all(session.to_string().as_bytes())?;
        fs::rename(new, self.path(id))
    }

    pub fn load(&self, id: u64) -> Result<Value, String> {
        let text = fs::read_to_string(self.path(id)).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// The saved sessions, the latest first.
    pub fn list(&self) -> Vec<Info> {
        let mut all: Vec<Info> = self
            .ids()
            .filter_map(|id| {
                let saved = fs::metadata(self.path(id)).and_then(|m| m.modified()).ok()?;
                let title = self.load(id).ok()?["title"].as_str()?.to_string();
                Some(Info { id, title, saved })
            })
            .collect();
        all.sort_by(|a, b| b.saved.cmp(&a.saved).then(b.id.cmp(&a.id)));
        all
    }
}

fn private() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options.write(true).mode(0o600);
    options
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn sessions_are_numbered_saved_and_listed_per_project() {
        let root = std::env::temp_dir().join(format!("tau-sessions-{}", std::process::id()));
        let store = Store::under(&root, Path::new("/work/tau"));
        let (first, second) = (store.create().unwrap(), store.create().unwrap());
        assert_eq!((first, second), (1, 2));
        assert!(store.list().is_empty(), "claimed but not saved");
        store.save(first, &json!({ "title": "fix it" })).unwrap();
        assert_eq!(store.load(first).unwrap()["title"], "fix it");
        assert_eq!(store.list().iter().map(|s| (s.id, s.title.as_str())).collect::<Vec<_>>(), [(1, "fix it")]);
        assert!(Store::under(&root, Path::new("/work/other")).list().is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}

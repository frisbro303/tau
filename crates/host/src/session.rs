//! Saved conversations: one JSON file each in `~/.tau/sessions/`, named by the session's id.
//! What's in one is the caller's, but for its `description`, what it's listed as. They hold
//! all that was said and what tools printed, so only the user can read them.

use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// The sessions there are.
pub struct Store {
    dir: PathBuf,
}

/// A saved session, as it's listed.
pub struct Info {
    pub id: u64,
    pub description: String,
    pub saved: SystemTime,
    /// It's owned by another session, saved with it: not one to resume on its own.
    pub owned: bool,
    pub plugin: String,
    pub listed: bool,
}

impl Store {
    /// The user's sessions, if there's a home to keep them in.
    pub fn new() -> Option<Self> {
        std::env::home_dir().map(|home| Self::under(home.join(".tau/sessions")))
    }

    /// Kept in `dir`.
    pub fn under(dir: PathBuf) -> Self {
        Self { dir }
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
        read(&self.path(id))
    }

    /// The saved sessions, the latest first.
    pub fn list(&self) -> Vec<Info> {
        let mut all: Vec<Info> = self
            .ids()
            .filter_map(|id| {
                let saved = fs::metadata(self.path(id)).and_then(|m| m.modified()).ok()?;
                let session = self.load(id).ok()?;
                let description = session["description"].as_str()?.to_string();
                let plugin = session["plugin"].as_str().unwrap_or("chat").to_string();
                let listed = session["listed"].as_bool().unwrap_or(plugin == "chat");
                Some(Info { id, description, saved, owned: session["owned"].as_bool().unwrap_or(false), plugin, listed })
            })
            .collect();
        all.sort_by(|a, b| b.saved.cmp(&a.saved).then(b.id.cmp(&a.id)));
        all
    }

    /// Take in the sessions saved as they were before: numbered anew in each of several
    /// folders. Each gets an id of its own.
    pub fn adopt(&self) {
        for folder in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let old = Store::under(folder.path());
            let mut ids: Vec<u64> = old.ids().collect();
            ids.sort();
            for id in ids {
                if let Err(e) = self.take(&old.path(id)) {
                    eprintln!("tau: couldn't take in {}: {e}", old.path(id).display());
                }
            }
        }
    }

    /// Move the old session at `path`.
    fn take(&self, path: &Path) -> Result<(), String> {
        let saved = fs::metadata(path).and_then(|m| m.modified()).map_err(|e| e.to_string())?;
        let mut session = read(path)?;
        let fields = session.as_object_mut().ok_or("it isn't a session")?;
        if let Some(title) = fields.remove("title") {
            fields.entry("description").or_insert(title);
        }
        let id = self.create().map_err(|e| e.to_string())?;
        self.save(id, &session).map_err(|e| e.to_string())?;
        // Listed by when it was last saved, as before.
        private().open(self.path(id)).and_then(|file| file.set_modified(saved)).map_err(|e| e.to_string())?;
        fs::remove_file(path).map_err(|e| e.to_string())
    }
}

fn read(path: &Path) -> Result<Value, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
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

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("tau-{name}-{}", std::process::id()))
    }

    #[test]
    fn sessions_have_ids_of_their_own_and_are_listed_by_description() {
        let root = temp("sessions");
        let store = Store::under(root.clone());
        let (first, second) = (store.create().unwrap(), store.create().unwrap());
        assert_eq!((first, second), (1, 2));
        assert!(store.list().is_empty(), "claimed but not saved");
        store.save(first, &json!({ "description": "fix it" })).unwrap();
        store.save(first, &json!({ "description": "fix it, and test it" })).unwrap();
        let listed: Vec<_> = store.list().into_iter().map(|s| (s.id, s.description)).collect();
        assert_eq!(listed, [(1, "fix it, and test it".into())]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn sessions_saved_in_folders_are_taken_in() {
        let root = temp("adopt");
        let store = Store::under(root.clone());
        let taken = store.create().unwrap();
        store.save(taken, &json!({ "description": "new" })).unwrap();
        for (folder, title) in [("a", "one"), ("b", "another")] {
            let old = Store::under(root.join(folder));
            let id = old.create().unwrap();
            old.save(id, &json!({ "title": title, "items": [] })).unwrap();
        }
        store.adopt();
        store.adopt();
        let mut listed: Vec<_> = store.list().into_iter().map(|s| s.description).collect();
        listed.sort();
        assert_eq!(listed, ["another", "new", "one"]);
        assert!(!root.join("a/1.json").exists() && !root.join("b/1.json").exists());
        fs::remove_dir_all(root).unwrap();
    }
}

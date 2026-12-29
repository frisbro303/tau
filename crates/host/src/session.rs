//! Saved conversations: one JSON file each in `~/.tau/sessions/`, named by the session's id.
//! They hold all that was said and what tools printed, so only the user can read them.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A saved session: its plugin, what it's listed as, what its plugin saved, what the plugins it
/// uses keep for it, and the sessions of those it owns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub plugin: String,
    pub description: String,
    /// It's owned by another session, saved with it: not one to resume on its own.
    pub owned: bool,
    /// It's listed among the sessions to resume.
    pub listed: bool,
    /// What its plugin saved, as it saved it.
    pub saved: Option<Value>,
    /// What the plugins it uses keep for it, by plugin.
    pub kept: BTreeMap<String, Value>,
    /// The sessions of those it owns, by the names its plugin gave them.
    pub children: BTreeMap<String, u64>,
}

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
        tau_config::file("sessions").map(Self::under)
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
    pub fn save(&self, id: u64, session: &Session) -> io::Result<()> {
        let new = self.dir.join(format!("{id}.new"));
        private().create(true).truncate(true).open(&new)?.write_all(&serde_json::to_vec(session)?)?;
        fs::rename(new, self.path(id))
    }

    pub fn load(&self, id: u64) -> Result<Session, String> {
        let text = fs::read_to_string(self.path(id)).map_err(|e| e.to_string())?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// The saved sessions, the latest first.
    pub fn list(&self) -> Vec<Info> {
        let mut all: Vec<Info> = self
            .ids()
            .filter_map(|id| {
                let saved = fs::metadata(self.path(id)).and_then(|m| m.modified()).ok()?;
                let Session { plugin, description, owned, listed, .. } = self.load(id).ok()?;
                Some(Info { id, description, saved, owned, plugin, listed })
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
        let session = |description: &str| Session { plugin: "chat".into(), description: description.into(), ..Session::default() };
        store.save(first, &session("fix it")).unwrap();
        store.save(first, &session("fix it, and test it")).unwrap();
        let listed: Vec<_> = store.list().into_iter().map(|s| (s.id, s.description)).collect();
        assert_eq!(listed, [(1, "fix it, and test it".into())]);
        fs::remove_dir_all(root).unwrap();
    }

    /// Every session in `$SAVES`, a copy of `~/.tau/sessions` brought up to date with
    /// `script/migrate`, reads.
    #[test]
    fn every_saved_session_reads() {
        let Ok(dir) = std::env::var("SAVES") else { return };
        let store = Store::under(dir.into());
        let ids: Vec<u64> = fs::read_dir(&store.dir).unwrap().filter_map(|entry| entry.unwrap().path().file_stem()?.to_str()?.parse().ok()).collect();
        for id in &ids {
            store.load(*id).unwrap_or_else(|why| panic!("{id}: {why}"));
        }
        assert!(!ids.is_empty());
    }
}

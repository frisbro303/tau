//! What an instance's plugin may do beyond itself ([`Grant`]), and the files it may use.

use std::path::{Path, PathBuf};

use super::*;

impl Tree {
    /// What the user picked for it: the user's to give, so its plugin may use it.
    pub fn picked(&mut self, at: Id, picked: Option<PathBuf>) {
        let picked = picked.and_then(|path| resolved(&path).ok()).map(|path| path.display().to_string());
        if let Some(path) = &picked
            && !self.has(at, &Grant::Files(path.clone()))
            && let Some(instance) = self.instances.get_mut(&at)
        {
            instance.picked.push(Grant::Files(path.clone()));
        }
        self.tell(at, Msg::Picked(picked));
    }

    /// Where what its plugin remembers is kept: `~/.tau/memory/<plugin>`.
    pub(super) fn memory(&self, at: Id) -> Option<PathBuf> {
        let name = &self.instances.get(&at)?.from.as_ref()?.name;
        Some(std::env::home_dir()?.join(".tau/memory").join(name))
    }

    /// What it may do beyond itself: what it's given, and what the user picked for it.
    pub fn grants(&self, at: Id) -> Vec<Grant> {
        self.instances.get(&at).map(|instance| instance.given.iter().chain(&instance.picked).cloned().collect()).unwrap_or_default()
    }

    pub(super) fn has(&self, at: Id, grant: &Grant) -> bool {
        self.instances.get(&at).is_some_and(|instance| instance.has(grant))
    }

    /// `path`, as it really is, if its plugin may read and write it.
    pub(super) fn may_use(&self, at: Id, path: &str) -> Result<PathBuf, String> {
        usable(&self.grants(at), path)
    }
}

/// `grant`, its path as it really is.
pub(super) fn real(grant: Grant) -> Result<Grant, String> {
    match grant {
        Grant::Files(path) => Ok(Grant::Files(resolved(Path::new(&path))?.display().to_string())),
        grant => Ok(grant),
    }
}

/// `path`, as it really is, if `grants` have it.
pub fn usable(grants: &[Grant], path: &str) -> Result<PathBuf, String> {
    let real = resolved(&from_home(path))?;
    match grants.iter().any(|grant| grant.covers(&Grant::Files(real.display().to_string()))) {
        true => Ok(real),
        false => Err(format!("{} hasn't been given it", real.display())),
    }
}

pub fn from_home(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// `path` with its links and `..` resolved, if it's there, or if a folder it'd be in is: what's
/// not there yet is taken as named, so long as none of it is `..`.
pub fn resolved(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("{} isn't a full path", path.display()));
    }
    let mut there = path;
    let mut rest = vec![];
    loop {
        if let Ok(real) = there.canonicalize() {
            return Ok(rest.iter().rev().fold(real, |real, name| real.join(name)));
        }
        match (there.parent(), there.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                there = parent;
            }
            _ => return Err(format!("there's no {}", path.display())),
        }
    }
}

/// What a plugin remembers, in `file`: as private as the sessions, since it may hold what was said.
pub(super) fn remember(file: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(file.parent().unwrap_or(Path::new("/")))?;
    write(file, text)?;
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))
}

/// `text` written to `file` whole, in folders made if need be: a new file, moved over the old.
pub(super) fn write(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let new = file.with_file_name(format!(".{}.tau-new", file.file_name().unwrap_or_default().to_string_lossy()));
    std::fs::write(&new, text)?;
    std::fs::rename(&new, file)
}

pub fn files(folder: &Path) -> std::io::Result<Vec<String>> {
    let mut all: Vec<String> = std::fs::read_dir(folder)?
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) { name + "/" } else { name }
        })
        .collect();
    all.sort();
    Ok(all)
}

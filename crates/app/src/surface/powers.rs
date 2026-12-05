//! What its plugin may do beyond itself ([`Grant`]), and the files it may use.

use super::*;

impl Surface {
    /// The user's asked to pick something for its plugin: what they pick, it's told, and may use.
    pub(super) fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let options = |files, directories| gpui::PathPromptOptions { files, directories, multiple: false, prompt: None };
        let home = std::env::home_dir().unwrap_or_default();
        let picked = match pick {
            Pick::File => cx.prompt_for_paths(options(true, false)),
            Pick::Folder => cx.prompt_for_paths(options(false, true)),
            Pick::New(name) => {
                let new = cx.prompt_for_new_path(&home, Some(&name));
                cx.spawn_in(window, async move |this, cx| {
                    let picked = new.await.ok().and_then(Result::ok).flatten();
                    this.update_in(cx, |this, window, cx| this.picked(picked, window, cx)).ok();
                })
                .detach();
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next());
            this.update_in(cx, |this, window, cx| this.picked(picked, window, cx)).ok();
        })
        .detach();
    }

    /// What the user picked: the user's to give, so its plugin may use it.
    pub(super) fn picked(&mut self, picked: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let picked = picked.and_then(|path| resolved(&path).ok()).map(|path| path.display().to_string());
        if let Some(path) = &picked
            && !self.has(&Grant::Files(path.clone()))
        {
            self.grants.push(Grant::Files(path.clone()));
        }
        self.tell(Event::Picked(picked), window, cx);
    }

    /// Where what its plugin remembers is kept: `~/.tau/memory/<plugin>`.
    pub(super) fn memory(&self) -> Option<PathBuf> {
        let name = &self.from.as_ref()?.name;
        Some(std::env::home_dir()?.join(".tau/memory").join(name))
    }

    pub(super) fn has(&self, grant: &Grant) -> bool {
        self.grants.iter().any(|mine| mine.covers(grant))
    }

    /// `path`, as it really is, if its plugin may read and write it.
    pub(super) fn may_use(&self, path: &str) -> Result<PathBuf, String> {
        usable(&self.grants, path)
    }

    pub(super) fn refused(&self, what: &str) -> Event {
        Event::Failed(format!("It may not {what}: it hasn't been given that."))
    }

    /// More its plugin may do, from its owner.
    pub(super) fn grant(&mut self, grant: Grant, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has(&grant) {
            self.grants.push(grant.clone());
            self.tell(Event::Granted(grant), window, cx);
        }
    }

    /// What `grant` covers, taken back from it and all it owns.
    pub(super) fn revoke(&mut self, grant: &Grant, window: &mut Window, cx: &mut Context<Self>) {
        let (gone, kept) = std::mem::take(&mut self.grants).into_iter().partition(|mine| grant.covers(mine));
        self.grants = kept;
        for gone in gone {
            self.tell(Event::Revoked(gone), window, cx);
        }
        let owned: Vec<Entity<Surface>> = self.children.values().filter(|child| child.presented.is_none()).map(|child| child.view.clone()).collect();
        for child in owned {
            child.update(cx, |child, cx| child.revoke(grant, window, cx));
        }
    }

    /// One it owns, by its key.
    pub(super) fn owned_child(&self, key: u64) -> Option<Entity<Surface>> {
        self.children.get(&key).filter(|child| child.presented.is_none()).map(|child| child.view.clone())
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
pub(super) fn usable(grants: &[Grant], path: &str) -> Result<PathBuf, String> {
    let real = resolved(&from_home(path))?;
    match grants.iter().any(|grant| grant.covers(&Grant::Files(real.display().to_string()))) {
        true => Ok(real),
        false => Err(format!("{} hasn't been given it", real.display())),
    }
}

pub(super) fn from_home(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// `path` with its links and `..` resolved, if it's there, or if a folder it'd be in is: what's
/// not there yet is taken as named, so long as none of it is `..`.
pub(super) fn resolved(path: &Path) -> Result<PathBuf, String> {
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

pub(super) fn files(folder: &Path) -> std::io::Result<Vec<String>> {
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

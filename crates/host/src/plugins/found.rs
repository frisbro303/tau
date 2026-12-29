use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tau_protocol::Manifest;

use super::instance::Sandboxed;
use super::wasm::{Resident, compiled_bytes, engine, fingerprint};

#[derive(Clone, Debug, PartialEq)]
pub struct Available {
    pub name: String,
    pub file: PathBuf,
    pub fingerprint: String,
}

impl Available {
    /// Installed: tau's own always are; another, if the user accepted this build of it (or
    /// whatever its file holds), and every command it uses.
    pub fn allowed(&self) -> bool {
        self.ours() || (self.accepted() && self.unaccepted().is_empty())
    }

    /// The build the user accepted is this one, or they accepted whatever its file holds.
    fn accepted(&self) -> bool {
        self.entry().build.as_ref() == Some(&self.fingerprint) || self.always()
    }

    /// Whatever its file holds runs, not only the build that was allowed.
    fn trusted(&self) -> bool {
        self.ours() || self.always()
    }

    fn always(&self) -> bool {
        self.entry().always.as_ref() == Some(&self.file)
    }

    /// What the user allowed of it.
    fn entry(&self) -> Allowed {
        allowed().remove(&self.name).unwrap_or_default()
    }

    /// The commands it uses that the user hasn't accepted.
    pub fn unaccepted(&self) -> Vec<String> {
        let accepted = self.entry().uses;
        self.uses().into_iter().filter(|used| !accepted.contains(used)).collect()
    }

    /// The commands its manifest says it uses.
    pub fn uses(&self) -> Vec<String> {
        self.read_manifest().map(|manifest| manifest.uses).unwrap_or_default()
    }

    /// Install it: this build of it, or (`always_`) whatever its file holds, and the commands
    /// it uses.
    pub fn allow(&self, always_: bool) -> Result<(), String> {
        if self.ours() {
            return Ok(());
        }
        let file = allowed_file().ok_or("there's no home to keep it in")?;
        let mut all = allowed();
        let uses = self.uses();
        let entry = match always_ {
            true => Allowed { always: Some(self.file.clone()), uses, ..Allowed::default() },
            false => Allowed { build: Some(self.fingerprint.clone()), uses, ..Allowed::default() },
        };
        all.insert(self.name.clone(), entry);
        tau_config::keep(&file, serde_json::to_string(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
    }

    fn ours(&self) -> bool {
        SHIPPED.contains(&self.name.as_str())
    }

    pub fn open(&self) -> Sandboxed {
        let check = (!self.trusted()).then(|| self.fingerprint.clone());
        Sandboxed::new(self.name.clone(), self.file.clone(), check)
    }

    /// What it says it is, once it's installed.
    pub fn manifest(&self) -> Option<Manifest> {
        self.allowed().then(|| self.read_manifest()).flatten()
    }

    /// What it says it is, installed or not: read once from each build.
    pub fn read_manifest(&self) -> Option<Manifest> {
        static KNOWN: std::sync::Mutex<Vec<(String, Option<Manifest>)>> = std::sync::Mutex::new(Vec::new());
        let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
        if !known.iter().any(|(fingerprint, _)| *fingerprint == self.fingerprint) {
            known.push((self.fingerprint.clone(), super::wasm::manifest(&self.file)));
        }
        known.iter().find(|(fingerprint, _)| *fingerprint == self.fingerprint).and_then(|(_, manifest)| manifest.clone())
    }
}

/// What the user allowed of a plugin, in `~/.tau/allowed.json`: one build of it, or whatever
/// its file holds, and the commands it uses.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Allowed {
    /// The fingerprint of the build allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<String>,
    /// The file whatever is in which is allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    always: Option<PathBuf>,
    #[serde(default)]
    uses: Vec<String>,
}

/// Tau's own, always allowed: those in `plugins/wasm`, which `Tau.app` ships.
pub const SHIPPED: [&str; 4] = ["cards", "chat", "editor", "reader"];

/// The plugins there are, as their files are now: the user's, in `~/.tau/plugins/`, and
/// those tau ships, where the user has none of their own.
pub fn available() -> Vec<Available> {
    let home = tau_config::file("plugins");
    let mut all: Vec<Available> = home.map(|dir| found(&dir).0).unwrap_or_default();
    for name in SHIPPED {
        if !all.iter().any(|plugin| plugin.name == name)
            && let Some(file) = shipped(name)
        {
            let fingerprint = std::fs::read(&file).map(|wasm| fingerprint(&wasm)).unwrap_or_default();
            all.push(Available { name: name.into(), file, fingerprint });
        }
    }
    all
}

/// A plugin as tau ships it: in the app, or as it's built where tau was (`plugins/*/<name>`),
/// whichever's newer, so a plugin rebuilt is taken up without bundling tau again.
fn shipped(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().and_then(|e| e.canonicalize()).ok()?;
    let bundled = exe.parent()?.parent()?.join(format!("Resources/plugins/{name}.wasm"));
    let plugins = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let built = ["wasm", "extended"].map(|kind| plugins.join(format!("{kind}/{name}/target/wasm32-unknown-unknown/release/{name}.wasm")));
    let made = |file: &PathBuf| std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut both: Vec<PathBuf> = std::iter::once(bundled).chain(built).filter(|file| file.is_file()).collect();
    both.sort_by_key(|file| std::cmp::Reverse(made(file)));
    both.iter().find(|file| fits(file)).or(both.first()).cloned()
}

pub(super) fn fits(file: &PathBuf) -> bool {
    static FITS: std::sync::Mutex<Vec<(PathBuf, Option<std::time::SystemTime>, bool)>> = std::sync::Mutex::new(Vec::new());
    let made = std::fs::metadata(file).and_then(|m| m.modified()).ok();
    let mut known = FITS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((.., fits)) = known.iter().find(|(had, when, _)| had == file && *when == made) {
        return *fits;
    }
    let fits = std::fs::read(file).is_ok_and(|wasm| Resident::fits(&wasm));
    known.retain(|(had, ..)| had != file);
    known.push((file.clone(), made, fits));
    fits
}

/// What the plugins put in ⌘⇧P; one not installed, to start, so it's asked about.
pub fn entries() -> Vec<tau_protocol::Offered> {
    let mut all = vec![];
    for plugin in available() {
        match plugin.manifest() {
            Some(manifest) => all.extend(manifest.entries.into_iter().map(|entry| tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: entry.id,
                name: entry.name,
                about: entry.about,
                keys: entry.keys,
                one: entry.one || entry.background,
                saved: None,
                background: entry.background,
                passing: entry.passing,
            })),
            None if !plugin.allowed() => all.push(tau_protocol::Offered {
                plugin: plugin.name.clone(),
                id: String::new(),
                name: format!("New {}", plugin.name),
                about: "not installed".into(),
                keys: None,
                one: false,
                saved: None,
                background: false,
                passing: false,
            }),
            None => {}
        }
    }
    all
}

/// One of tau's own, `name`. If there's none, opening it says so.
pub fn ours(name: &str) -> Available {
    named(name).unwrap_or_else(|| Available {
        name: name.into(),
        file: tau_config::file("plugins").unwrap_or_default().join(format!("{name}.wasm")),
        fingerprint: String::new(),
    })
}

/// Chat, the session new sessions are.
pub fn chat() -> Available {
    ours("chat")
}

pub fn named(name: &str) -> Option<Available> {
    available().into_iter().find(|plugin| plugin.name == name)
}

fn allowed_file() -> Option<PathBuf> {
    tau_config::file("allowed.json")
}

/// What the user allowed, by plugin; nothing, if it can't be read.
fn allowed() -> BTreeMap<String, Allowed> {
    let text = allowed_file().and_then(|file| std::fs::read_to_string(file).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The plugins in `dir`, as their files are now: and what's wrong with the files that aren't.
pub fn found(dir: &Path) -> (Vec<Available>, Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return (vec![], vec![]) };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm")).collect();
    files.sort();
    let (mut plugins, mut problems) = (vec![], vec![]);
    for file in files {
        let name = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
        match checked(&file) {
            Ok(_) if !valid(&name) => problems.push(format!("{}: a plugin's name (its file's) is letters, digits, `_` and `-`", file.display())),
            Ok(fingerprint) => plugins.push(Available { name, file, fingerprint }),
            Err(why) => problems.push(format!("{}: {why}", file.display())),
        }
    }
    (plugins, problems)
}

/// Whether `file` is one of our plugins: its fingerprint, if it is.
fn checked(file: &Path) -> Result<String, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("can't read it: {e}"))?;
    let component = compiled_bytes(bytes.clone())?;
    let exports = component.component_type();
    match exports.exports(engine()).any(|(name, _)| name == "update") {
        true => Ok(fingerprint(&bytes)),
        false => Err("it's a plugin of an earlier tau: build it again".into()),
    }
}

pub(super) fn valid(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

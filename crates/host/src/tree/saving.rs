//! Saving an instance, its plugin reloaded when its file changes, allowing a plugin first, and
//! what's kept for tau to reopen once it's relaunched.

use std::path::PathBuf;
use std::time::SystemTime;

use serde_json::Value;
use tau_protocol::Msg;

use super::{Id, Out, Tree, running};
use crate::plugins::Available;

impl Tree {
    /// It's saved as its plugin last gave it, with what's tau's of it: what it's called, what the
    /// plugins it uses keep for it, and the sessions of those it owns. Saved for the first time,
    /// its owner's saved with it in.
    pub(super) fn save_session(&mut self, at: Id) -> Result<(), String> {
        let Some(instance) = self.instances.get(&at).filter(|instance| !instance.resident) else { return Ok(()) };
        let (Some(model), Some(store)) = (instance.saved.clone(), &self.store) else { return Ok(()) };
        let model = serde_json::from_str(&model).unwrap_or(Value::String(model));
        let children: Vec<Value> = instance
            .children
            .iter()
            .filter_map(|(name, child)| Some(serde_json::json!({ "id": name, "session": self.instances.get(&child.id)?.session? })))
            .collect();
        let mut session = serde_json::json!({
            "plugin": instance.plugin(),
            "description": instance.description(),
            "kept": instance.kept,
            "model": model,
            "children": children,
        });
        if instance.owned {
            session["owned"] = true.into();
        }
        if instance.listed {
            session["listed"] = true.into();
        }
        let id = match instance.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &session).map_err(|e| e.to_string())?;
        let Some(instance) = self.instances.get_mut(&at) else { return Ok(()) };
        if instance.session.replace(id).is_none()
            && let Some((owner, _)) = instance.owner
            && self.instances.get(&owner).is_some_and(|owner| owner.saved.is_some())
        {
            self.save_session(owner).ok();
        }
        Ok(())
    }

    /// Its plugin, anew, from its file as it is now: what it saved is handed to the new one
    /// (what the plugins it uses have of it, and what it owns, stay as they are, unless the new
    /// one says otherwise). Not while it's working.
    pub(super) fn reload(&mut self, at: Id) {
        let Some(name) = self.instances.get(&at).and_then(|instance| instance.from.as_ref()).map(|from| from.name.clone()) else { return };
        if self.working_in(at) {
            return self.queue.push_back((at, Msg::Failed("Still working: reload the plugin once the turn has ended.".into())));
        }
        let Some(plugin) = crate::plugins::named(&name) else {
            return self.queue.push_back((at, Msg::Failed(format!("There's no plugin “{name}” to reload."))));
        };
        let opened = running::posted(Box::new(plugin.open()), self.outbox(at));
        let Some(instance) = self.instances.get_mut(&at) else { return };
        instance.runner.swap(opened);
        let saved = match instance.asking.take() {
            Some((_, saved)) => saved,
            None => instance.saved.clone(),
        };
        (instance.loaded, instance.from) = (changed(&plugin), Some(plugin.clone()));
        (instance.ui, instance.blocks) = (None, vec![]);
        self.out.push(Out::Reloaded(at));
        self.forget_calls(at);
        match plugin.allowed() {
            true => self.opened(at, saved),
            false => {
                if let Some(instance) = self.instances.get_mut(&at) {
                    instance.asking = Some((plugin, saved));
                }
            }
        }
    }

    /// Each instance's plugin reloaded if its file has changed since, and it's idle: not once
    /// tau itself has been rebuilt, as they may be of the new tau, to be relaunched into.
    pub fn check_plugins(&mut self) {
        if let Some(asked) = tau_config::file("relaunch").filter(|asked| !cfg!(test) && asked.exists()) {
            std::fs::remove_file(asked).ok();
            self.queue.push_back((self.root, Msg::Pressed("relaunch".into())));
            self.settle();
        }
        if rebuilt() {
            return;
        }
        let changed: Vec<Id> = self
            .instances
            .iter()
            .filter(|(_, instance)| instance.from.as_ref().is_some_and(|from| changed(from) != instance.loaded))
            .map(|(id, _)| *id)
            .filter(|id| !self.working_in(*id))
            .collect();
        for at in changed {
            self.reload(at);
        }
        self.settle();
    }

    /// Its plugin allowed, this version or always: it's started.
    pub fn allow(&mut self, at: Id, always: bool) {
        let Some((plugin, saved)) = self.instances.get_mut(&at).and_then(|instance| instance.asking.take()) else { return };
        if let Err(why) = plugin.allow(always) {
            eprintln!("tau: couldn't keep that {} is allowed: {why}", plugin.name);
        }
        self.opened(at, saved);
        self.settle();
    }

    /// Its plugin not allowed: its owner's asked to close it.
    pub fn refuse(&mut self, at: Id) {
        if let Some((owner, name)) = self.instances.get(&at).and_then(|instance| instance.owner.clone()) {
            self.queue.push_back((owner, Msg::Child { id: name, body: tau_protocol::Message::Close }));
        }
        self.settle();
    }

    /// Every instance takes up its plugin's newest build once it's idle: what will, said.
    pub(super) fn reload_plugins(&mut self) -> Msg {
        if rebuilt() {
            return Msg::Plugins("Tau itself has been rebuilt since it started: relaunch it to take up its plugins with it.".into());
        }
        crate::plugins::reload();
        let mut newer = vec![];
        for instance in self.instances.values_mut().filter(|instance| !instance.closing) {
            if let Some(from) = &instance.from
                && let Some(now) = crate::plugins::named(&from.name)
                && (now.file != from.file || changed(&now) != instance.loaded)
            {
                newer.push(from.name.clone());
                instance.loaded = None;
            }
        }
        newer.sort();
        newer.dedup();
        Msg::Plugins(match newer.is_empty() {
            true => "Every session's plugin is as it was built last; tools and skills are read again.".into(),
            false => format!("Reloading {} with their new builds, each once it's idle.", newer.join(", ")),
        })
    }

    /// For tau to relaunch: all that was saved before saved as it is now, and the sessions
    /// `open` (by name under the root, the one shown first) kept, to be reopened.
    pub fn keep_for_relaunch(&mut self, open: &[String]) -> Result<(), String> {
        let saved: Vec<Id> = self.instances.iter().filter(|(_, instance)| instance.session.is_some()).map(|(id, _)| *id).collect();
        for at in saved {
            self.save_session(at).ok();
        }
        let root = self.instances.get(&self.root).ok_or("there's no window")?;
        let sessions: Vec<u64> = open.iter().filter_map(|name| root.children.get(name)).filter_map(|child| self.instances.get(&child.id)?.session).collect();
        let file = reopen_file().ok_or("there's no home")?;
        tau_config::keep(&file, Value::from(sessions).to_string()).map_err(|e| e.to_string())
    }
}

/// Where the sessions open when tau relaunched are kept, for it to reopen.
fn reopen_file() -> Option<PathBuf> {
    tau_config::file("reopen.json")
}

/// The sessions open when tau relaunched, to reopen: read once.
pub fn reopened() -> Vec<u64> {
    if cfg!(test) {
        return vec![];
    }
    let Some(file) = reopen_file() else { return vec![] };
    let Ok(kept) = std::fs::read_to_string(&file) else { return vec![] };
    std::fs::remove_file(&file).ok();
    serde_json::from_str(&kept).unwrap_or_default()
}

/// Whether tau's own program has changed since it started.
fn rebuilt() -> bool {
    static STARTED: std::sync::OnceLock<Option<SystemTime>> = std::sync::OnceLock::new();
    let made = || std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified()).ok();
    let started = *STARTED.get_or_init(made);
    started.is_some() && made() != started
}

/// Tau, opened again once this one's quit: its app, or as it was run.
pub fn relaunch() -> std::io::Result<()> {
    use std::os::unix::process::CommandExt as _;
    let exe = std::env::current_exe()?;
    let app = exe.ancestors().nth(3).filter(|app| app.extension().is_some_and(|ext| ext == "app"));
    if let Some(app) = app {
        let inside = app.join("Contents/MacOS").join(exe.file_name().unwrap_or_default());
        if !inside.is_file() || !app.join("Contents/Info.plist").is_file() {
            return Err(std::io::Error::other(format!("{} isn't whole, so it wouldn't open: build it again", app.display())));
        }
    } else if !exe.is_file() {
        return Err(std::io::Error::other(format!("{} is gone", exe.display())));
    }
    let mut command = std::process::Command::new("/bin/sh");
    command.args(["-c", "while kill -0 \"$0\" 2>/dev/null; do sleep 0.1; done; exec \"$@\""]).arg(std::process::id().to_string());
    match app {
        Some(app) => command.arg("/usr/bin/open").arg("-n").arg(app),
        None => command.arg(&exe),
    };
    command.process_group(0).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(drop)
}

pub fn changed(plugin: &Available) -> Option<SystemTime> {
    std::fs::metadata(&plugin.file).and_then(|m| m.modified()).ok()
}

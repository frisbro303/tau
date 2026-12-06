//! Saving it, its plugin reloaded when its file changes, and allowing a plugin first.

use super::*;

impl Surface {
    pub(super) fn save_session(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (Some(state), Some(store)) = (self.saved.clone(), &self.store) else { return Ok(()) };
        let mut session: serde_json::Map<String, Value> = serde_json::from_str(&state).map_err(|e| e.to_string())?;
        session.insert("plugin".into(), self.plugin.name().into());
        session.insert("description".into(), self.description().into());
        session.insert("agent".into(), self.agents.save());
        session.insert("grants".into(), serde_json::to_value(&self.grants).unwrap_or_default());
        if self.owned {
            session.insert("owned".into(), true.into());
        }
        if self.listed {
            session.insert("listed".into(), true.into());
        }
        session.insert("next".into(), self.next.into());
        let children: Vec<Value> = self
            .children
            .iter()
            .filter(|(_, child)| child.presented.is_none())
            .filter_map(|(&key, child)| Some(serde_json::json!({ "key": key, "session": child.view.read(cx).session?, "present": child.present })))
            .collect();
        session.insert("children".into(), children.into());
        let id = match self.session {
            Some(id) => id,
            None => store.create().map_err(|e| e.to_string())?,
        };
        store.save(id, &Value::Object(session)).map_err(|e| e.to_string())?;
        if self.session.replace(id).is_none() {
            cx.emit(SurfaceEvent::Stored);
        }
        Ok(())
    }

    /// Its plugin, anew, from its file as it is now: what it had is handed to the new one
    /// (its agents, and what's shown, stay tau's). Not while a turn runs.
    pub(super) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.from.as_ref().map(|from| from.name.clone()) else { return };
        if self.working(cx) {
            return self.say("Still working: reload the plugin once the turn has ended.".into(), window, cx);
        }
        let Some(plugin) = tau_host::sandboxed::named(&name) else {
            return self.say(format!("There's no plugin “{name}” to reload."), window, cx);
        };
        // What the one before owned and never saved was its own, not to be gone on with.
        let unsaved: Vec<u64> =
            self.children.iter().filter(|(_, child)| child.presented.is_none() && child.view.read(cx).session.is_none()).map(|(&key, _)| key).collect();
        for key in unsaved {
            self.close_child(key, window, cx);
        }
        self.plugin.swap(Box::new(plugin.open()));
        let saved = match self.asking.take() {
            Some((_, saved)) => saved,
            None => self.saved.clone(),
        };
        (self.loaded, self.from) = (changed(&plugin), Some(plugin.clone()));
        (self.layout, self.pinned) = (None, true);
        self.blocks.clear();
        self.told.clear();
        self.transcript.reset();
        crate::pick::forget();
        if plugin.allowed() {
            self.opened(saved, window, cx);
            self.sync(window, cx);
        } else {
            self.asking = Some((plugin, saved));
        }
        cx.notify();
    }

    /// Its plugin, and those of the surfaces in it, reloaded if their files have changed
    /// since, and they're idle: not once tau itself has been rebuilt, as they may be of the
    /// new tau, to be relaunched into.
    pub(super) fn check_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if rebuilt() {
            return;
        }
        if let Some(from) = &self.from
            && !self.working(cx)
            && changed(from) != self.loaded
        {
            self.reload(window, cx);
        }
        let children: Vec<Entity<Surface>> = self.children.values().chain(&self.closing).map(|child| child.view.clone()).collect();
        for child in children {
            child.update(cx, |child, cx| child.check_plugins(window, cx));
        }
    }

    pub(super) fn allow(&mut self, always: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((plugin, saved)) = self.asking.take() else { return };
        if let Err(why) = plugin.allow(always) {
            eprintln!("tau: couldn't keep that {} is allowed: {why}", plugin.name);
        }
        self.opened(saved, window, cx);
        self.show(window, cx);
    }
}

/// Where the sessions open when tau relaunched are kept, for it to reopen.
fn reopen_file() -> Option<PathBuf> {
    std::env::home_dir().map(|home| home.join(".tau/reopen.json"))
}

impl Surface {
    /// What its plugin last gave, saved, and so for all it owns: those saved before.
    fn save_all(&mut self, cx: &mut Context<Self>) {
        if self.session.is_some() {
            self.save_session(cx).ok();
        }
        let owned: Vec<Entity<Surface>> = self.children.values().filter(|child| child.presented.is_none()).chain(&self.closing).map(|child| child.view.clone()).collect();
        for child in owned {
            child.update(cx, |child, cx| child.save_all(cx));
        }
    }

    /// The window's: tau quits and opens again from its app as it is now, the sessions `open`
    /// (by key, the one shown first) reopened. A moment first, for what's on its way to be saved.
    pub(super) fn relaunch(&mut self, open: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            this.update_in(cx, |this, window, cx| {
                this.save_all(cx);
                let saved: Vec<u64> = open
                    .iter()
                    .filter_map(|key| this.children.get(key))
                    .filter(|child| child.presented.is_none())
                    .filter_map(|child| child.view.read(cx).session)
                    .collect();
                let kept = reopen_file().ok_or("there's no home".to_string()).and_then(|file| std::fs::write(file, Value::from(saved).to_string()).map_err(|e| e.to_string()));
                match kept.and_then(|()| relaunch().map_err(|e| e.to_string())) {
                    Ok(()) => {
                        tau_host::jobs::kill_all();
                        cx.quit();
                    }
                    Err(why) => this.say(format!("Couldn't relaunch: {why}."), window, cx),
                }
            })
            .ok();
        })
        .detach();
    }

    /// The window's, opened: the sessions open when tau relaunched, reopened.
    pub(super) fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = reopen_file() else { return };
        let Ok(kept) = std::fs::read_to_string(&file) else { return };
        std::fs::remove_file(&file).ok();
        let ids: Vec<u64> = serde_json::from_str(&kept).unwrap_or_default();
        for id in ids {
            if let Err(why) = self.start(Target::Saved(id), window, cx) {
                eprintln!("tau: couldn't reopen session {id}: {why}");
            }
        }
    }

    /// The window's: every instance takes up its plugin's newest build once it's idle; what
    /// will, said.
    pub(super) fn reload_plugins(&mut self, cx: &mut Context<Self>) -> Event {
        if rebuilt() {
            return Event::Plugins("Tau itself has been rebuilt since it started: relaunch it to take up its plugins with it.".into());
        }
        tau_host::plugins::reload();
        let mut newer = vec![];
        self.newer_plugins(&mut newer, cx);
        newer.sort();
        newer.dedup();
        Event::Plugins(match newer.is_empty() {
            true => "Every session's plugin is as it was built last; tools and skills are read again.".into(),
            false => format!("Reloading {} with their new builds, each once it's idle.", newer.join(", ")),
        })
    }

    fn newer_plugins(&mut self, newer: &mut Vec<String>, cx: &mut Context<Self>) {
        if let Some(from) = &self.from
            && let Some(now) = tau_host::sandboxed::named(&from.name)
            && (now.file != from.file || changed(&now) != self.loaded)
        {
            newer.push(from.name.clone());
            self.loaded = None;
        }
        let owned: Vec<Entity<Surface>> = self.children.values().filter(|child| child.presented.is_none()).map(|child| child.view.clone()).collect();
        for child in owned {
            child.update(cx, |child, cx| child.newer_plugins(newer, cx));
        }
    }
}

/// Whether tau's own program has changed since it started.
fn rebuilt() -> bool {
    static STARTED: std::sync::OnceLock<Option<SystemTime>> = std::sync::OnceLock::new();
    let made = || std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified()).ok();
    let started = *STARTED.get_or_init(made);
    started.is_some() && made() != started
}

/// Tau, opened again once this one's quit: its app, or as it was run.
fn relaunch() -> std::io::Result<()> {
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

/// Tau's own question, before a plugin it hasn't been allowed to runs: the plugin has no part in it.
pub(super) fn consent(plugin: &Available) -> Node {
    let text = |text: String, tone: Option<Tone>, bold: bool, small: bool| Node::Text(Text { text, tone, bold, small, ..Text::default() });
    let can = [
        "show what it likes, and read what you type in it",
        "read and change any of your files",
        "run agents on your models, with tau's tools: they can read and change any of your files and run any command",
        "see every session, what each has been given, and what they say to each other",
        "start other plugins, and give them any of this",
        "save its sessions",
    ];
    let button = |label: &str, press: &str| Node::Button { label: label.into(), press: press.into() };
    let mut children = vec![
        text(format!("Run the plugin “{}”?", plugin.name), None, true, false),
        text(format!("From {}. Tau hasn't run it before. Allowed, it can:", plugin.file.display()), Some(Tone::Muted), false, true),
    ];
    children.extend(can.map(|can| text(format!("• {can}"), None, false, true)));
    children.push(text(
        "Allowed this version, you're asked again if the file changes. Always allowed, its rebuilds run without asking: for plugins you're making.".into(),
        Some(Tone::Dim),
        false,
        true,
    ));
    let buttons = vec![
        Node::Space,
        button("Close", "refuse"),
        button("Always allow this file", "always"),
        button("Allow this version", "allow"),
    ];
    children.push(Node::Row { children: buttons, gap: 8, center: true });
    Node::Frame(Frame { children, fill: Some(Fill::Background), pad: (20, 20), gap: 12, round: Round::Medium, ..Frame::default() })
}

pub fn changed(plugin: &Available) -> Option<SystemTime> {
    std::fs::metadata(&plugin.file).and_then(|m| m.modified()).ok()
}

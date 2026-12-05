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
            return self.say("Still working: reload the plugin (⌘R) once the turn has ended.".into(), window, cx);
        }
        let Some(plugin) = tau_agent::sandboxed::named(&name) else {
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
    /// since, and they're idle.
    pub(super) fn check_plugins(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

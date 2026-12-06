//! Talking to its plugin: telling it what happens, and doing what it asks, moved past
//! what's been typed since it was told.

use super::*;

impl Surface {
    /// Its plugin's opened with what it saved, and the time, after it's told what it owns (restored with it),
    /// and then told what it may do.
    pub(super) fn opened(&mut self, saved: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.root && !self.children.is_empty() {
            let owned = self.retold(cx);
            self.tell(owned, window, cx);
        }
        self.tell(Event::Opened { saved }, window, cx);
        self.tell(clock(), window, cx);
        if let Some(memory) = self.memory() {
            self.tell(Event::Recalled(std::fs::read_to_string(memory).ok()), window, cx);
        }
        for grant in self.grants.clone() {
            self.tell(Event::Granted(grant), window, cx);
        }
    }

    pub(super) fn tell(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let edited = match &event {
            Event::Edited { field, from, to, text } => Some((field.clone(), Some(Changed { from: *from, to: *to, len: text.len() }))),
            Event::Typed { field, .. } => Some((field.clone(), None)),
            _ => None,
        };
        let closing = matches!(event, Event::Closing);
        let (sent, answer) = self.plugin.tell(event);
        if closing {
            self.closed = Some(sent);
        }
        if let Some((field, changed)) = edited {
            self.unanswered.push((sent, field, changed));
        }
        if let Some(answer) = answer {
            self.answered(answer, window, cx);
        }
    }

    /// `at` in editor `field`'s text as its plugin had it, where it is now.
    pub(super) fn moved(&self, field: &str, at: usize, since: u64) -> usize {
        self.typed_since(field, since).fold(at, |at, changed| changed.moved(at))
    }

    /// What's been typed in editor `field` since event `since` was told.
    fn typed_since(&self, field: &str, since: u64) -> impl Iterator<Item = &Changed> {
        self.unanswered.iter().filter(move |(sent, id, _)| *sent > since && id == field).filter_map(|(.., changed)| changed.as_ref())
    }

    /// What its plugin asks of an editor, answering event `since`: moved past what's been
    /// typed since.
    pub(super) fn rebased(&self, effect: Effect, since: u64) -> Effect {
        let moved = |id: &str, at| self.moved(id, at, since);
        match effect {
            Effect::Edit { id, from, to, text } => Effect::Edit { from: moved(&id, from), to: moved(&id, to), id, text },
            Effect::Select { id, from, to } => Effect::Select { from: moved(&id, from), to: moved(&id, to), id },
            Effect::Mark { id, marks } => {
                let marks = marks.into_iter().map(|mark| Mark { from: moved(&id, mark.from), to: moved(&id, mark.to), ..mark }).collect();
                Effect::Mark { id, marks }
            }
            effect => effect,
        }
    }

    /// What its plugin asked for, done; what comes of it, told.
    pub(super) fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        for skipped in &answer.skipped {
            inspect::noted(self.slot, skipped);
        }
        if !self.plugin.current(&answer) {
            return;
        }
        if let Some(saved) = answer.saved {
            self.saved = saved;
        }
        let mut events = vec![];
        let mut crossed = vec![];
        for (since, effect) in answer.effects {
            let typed_in = |id: &str| self.unanswered.iter().any(|(sent, field, _)| *sent > since && field == id);
            match &effect {
                // A line set as it was before what's been typed since: what's typed stands,
                // and its plugin's told it.
                Effect::SetField { id, .. } if typed_in(id) && matches!(self.fields.get(id).map(|f| &f.view), Some(View::Line(_))) => continue,
                Effect::Edit { id, .. } | Effect::SetField { id, .. } if typed_in(id) && !crossed.contains(id) => crossed.push(id.clone()),
                _ => {}
            }
            let effect = self.rebased(effect, since);
            events.extend(self.perform(effect, window, cx));
        }
        self.unanswered.retain(|(sent, ..)| *sent > answer.told);
        for event in events {
            self.tell(event, window, cx);
        }
        // Its plugin changed an editor's text as it was before what's been typed since: what's
        // typed will reach it as typed in the text without its change, so it's told the text
        // as it is now, whole, after that (as long as its copy, whatever went where).
        for field in crossed {
            if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&field) {
                let text = editor.read(cx).text().to_string();
                let (_, answer) = self.plugin.tell(Event::Edited { field, from: 0, to: text.len(), text });
                if let Some(answer) = answer {
                    self.answered(answer, window, cx);
                }
            }
        }
        if self.closed.is_some_and(|closed| answer.told >= closed) {
            (self.closed, self.ended) = (None, true);
            self.ended(cx);
        }
        // Its plugin didn't start one: a chat, alone.
        if std::mem::take(&mut self.starting)
            && self.children.is_empty()
            && let Ok(key) = self.start(Target::New("chat".into()), window, cx)
        {
            self.focus(key, window, cx);
        }
        cx.notify();
    }

    pub(super) fn perform(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) -> Vec<Event> {
        let event = match effect {
            Effect::Show { block, node, growing } => {
                match self.blocks.iter_mut().rev().find(|b| b.id == block) {
                    Some(shown) => (shown.node, shown.growing) = (node, growing),
                    None => self.blocks.push(Block { id: block, node, growing, slot: crate::nodes::next_slot() }),
                }
                None
            }
            Effect::Append { block, text } => {
                if let Some(source) = self.blocks.iter_mut().rev().find(|b| b.id == block).and_then(|b| source_in(&mut b.node)) {
                    source.push_str(&text);
                }
                None
            }
            Effect::Clear => {
                self.blocks.clear();
                self.transcript.reset();
                crate::pick::forget();
                (self.session, self.description, self.saved) = (None, None, None);
                None
            }
            Effect::Layout(node) => {
                self.lay_out(node, window, cx);
                None
            }
            Effect::SetField { id, text } => {
                if let Some(field) = self.fields.get(&id) {
                    field.view.set_text(text, cx);
                }
                None
            }
            Effect::Edit { id, from, to, text } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.edit(from, to, &text, cx));
                }
                None
            }
            Effect::Select { id, from, to } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.select(from, to, cx));
                }
                None
            }
            Effect::FocusField(id) => {
                self.focus_field(&id, window, cx);
                None
            }
            Effect::Mark { id, marks } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
                }
                None
            }
            Effect::Wake { after, tag } => {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(after)).await;
                    this.update_in(cx, |this, window, cx| this.tell(Event::Woke(tag), window, cx)).ok();
                })
                .detach();
                None
            }
            Effect::Check { id, tag, source } => {
                let (send, found) = futures::channel::oneshot::channel();
                crate::typeset::check((self.slot, id.clone()), source, move |problems| drop(send.send(problems)));
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(problems) = found.await {
                        this.update_in(cx, |this, window, cx| this.tell(Event::Checked { id, tag, problems }, window, cx)).ok();
                    }
                })
                .detach();
                None
            }
            Effect::Pick(_) if !self.has(&Grant::Pick) => Some(self.refused("ask you to pick a file")),
            Effect::Pick(pick) => {
                self.pick(pick, window, cx);
                None
            }
            Effect::Read(path) => {
                let text = self.may_use(&path).and_then(|file| std::fs::read_to_string(file).map_err(|e| e.to_string()));
                Some(Event::Read { path, text })
            }
            Effect::Write { path, text } => {
                let done = self.may_use(&path).and_then(|file| write(&file, &text).map_err(|e| e.to_string()));
                Some(Event::Wrote { path, done })
            }
            Effect::List(path) => {
                let files = self.may_use(&path).and_then(|folder| files(&folder).map_err(|e| e.to_string()));
                Some(Event::Files { path, files })
            }
            Effect::Watch(path) => self.watch(path, window, cx),
            Effect::Unwatch(path) => {
                self.unwatch(&path);
                None
            }
            Effect::Scroll(scroll) => {
                let page = self.scroll.bounds().size.height * 0.5;
                match scroll {
                    Scroll::Up => self.scroll_by(px(60.)),
                    Scroll::Down => self.scroll_by(-px(60.)),
                    Scroll::PageUp => self.scroll_by(page),
                    Scroll::PageDown => self.scroll_by(-page),
                    Scroll::End => {
                        self.scroll.scroll_to_bottom();
                        self.ending = true;
                    }
                }
                None
            }
            Effect::Remember(text) => {
                let memory = self.memory().ok_or_else(|| "there's nowhere to keep it".to_string());
                let kept = memory.and_then(|file| remember(&file, &text).map_err(|e| e.to_string()));
                kept.err().map(|why| Event::Failed(format!("Couldn't remember that: {why}")))
            }
            Effect::Describe(description) => {
                self.description = Some(description);
                None
            }
            Effect::Listed => {
                self.listed = true;
                None
            }
            Effect::Save => self.save_session(cx).err().map(|why| Event::Failed(format!("Couldn't save the conversation: {why}"))),
            Effect::Agent(id, Command::Create(setup)) if !self.has(&Grant::Models) || (setup.tools != Some(vec![]) && !self.has(&Grant::Tools)) => {
                let what = if self.has(&Grant::Models) { "tau's tools" } else { "your models" };
                Some(Event::Agent(id, Heard::Error(format!("It hasn't been given {what}."))))
            }
            Effect::Agent(id, command) => {
                let ticking = self.agents.working();
                let heard = self.agents.command(id, command);
                if !ticking && self.agents.working() {
                    self.tick(cx);
                }
                heard.map(|heard| Event::Agent(id, heard))
            }
            Effect::Copy(_) if !self.has(&Grant::Clipboard) => Some(self.refused("use the clipboard")),
            Effect::Copy(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                None
            }
            Effect::ListPlugins => Some(Event::Plugins(match tau_host::plugins::ready() {
                Some(loaded) => tau_host::plugins::report(&loaded),
                None => "The plugins are still loading.".into(),
            })),
            Effect::YourTurn => {
                self.unseen = !self.shown;
                cx.emit(SurfaceEvent::Idle);
                None
            }
            Effect::ListSessions | Effect::ListCommands | Effect::Run { .. } | Effect::Focus(_) | Effect::Reload(_) | Effect::Shortcuts(_) if !self.root => Some(self.refused("manage the window")),
            Effect::Start(Target::Open(_) | Target::Saved(_)) if !self.root => Some(self.refused("open sessions")),
            Effect::ListSessions => Some(Event::Sessions(self.listed(cx))),
            Effect::ListCommands => Some(Event::Commands(tau_host::sandboxed::commands())),
            Effect::Run { plugin, id, mut open } => {
                open.extend(self.saved_of(&plugin, cx));
                Some(match tau_host::sandboxed::command(&plugin, &id, &open) {
                    Ok(said) => Event::Commanded(said),
                    Err(why) => Event::Failed(format!("{plugin}: {why}")),
                })
            }
            Effect::ListOpeners => Some(Event::Openers(tau_host::sandboxed::openers())),
            Effect::StartIfThere(name) if tau_host::sandboxed::named(&name).is_none() => None,
            Effect::StartIfThere(name) => {
                return match self.start(Target::New(name), window, cx) {
                    Ok(key) => vec![self.retold(cx), Event::Started(key)],
                    Err(why) => vec![Event::Failed(why)],
                };
            }
            Effect::Start(target) => {
                return match self.start(target, window, cx) {
                    Ok(key) => vec![self.retold(cx), Event::Started(key)],
                    Err(why) => vec![Event::Failed(why)],
                };
            }
            Effect::Focus(key) => {
                self.focus(key, window, cx);
                None
            }
            Effect::Shortcuts(keys) => {
                crate::keymap(cx, &keys);
                None
            }
            Effect::Reload(key) => {
                if let Some(child) = self.children.get(&key).map(|child| child.view.clone()) {
                    child.update(cx, |child, cx| {
                        child.reload(window, cx);
                        child.show(window, cx);
                    });
                }
                None
            }
            Effect::CloseSession(key) => {
                self.close_child(key, window, cx);
                Some(self.retold(cx))
            }
            Effect::Send { to: Peer::Owner, body: Message::Presence(presence) } if self.presence.as_ref() == Some(&presence) => None,
            Effect::Send { to: Peer::Owner, body } => {
                if let Message::Presence(presence) = &body {
                    self.presence = Some(presence.clone());
                }
                if !self.root {
                    inspect::said(self.slot, self.owner_slot, &body);
                    cx.emit(SurfaceEvent::Message(body));
                }
                None
            }
            Effect::Send { to: Peer::Child(key), body } => {
                if let Some(child) = self.owned_child(key) {
                    inspect::said(self.slot, child.read(cx).slot, &body);
                    child.update(cx, |child, cx| child.tell(Event::Message { from: Peer::Owner, body }, window, cx));
                }
                None
            }
            Effect::Grant { to, grant } => match (self.owned_child(to), real(grant)) {
                (_, Err(why)) => Some(Event::Failed(format!("Couldn't give that: {why}"))),
                (Some(child), Ok(grant)) if self.has(&grant) => {
                    child.update(cx, |child, cx| child.grant(grant, window, cx));
                    None
                }
                _ => Some(self.refused("give that")),
            },
            Effect::Revoke { to, grant } => {
                if let (Some(child), Ok(grant)) = (self.owned_child(to), real(grant)) {
                    child.update(cx, |child, cx| child.revoke(&grant, window, cx));
                }
                None
            }
            Effect::Relaunch { .. } | Effect::ReloadPlugins if !self.root => Some(self.refused("relaunch tau or reload its plugins")),
            Effect::Relaunch { open } => {
                self.relaunch(open, window, cx);
                None
            }
            Effect::ReloadPlugins => Some(self.reload_plugins(cx)),
            Effect::Inspect if !self.has(&Grant::Inspect) => Some(self.refused("see the tree")),
            Effect::Inspect => Some(self.inspected(cx.entity_id(), cx)),
            Effect::Clock => Some(clock()),
            Effect::Present(key) => match self.owned_child(key) {
                Some(child) if self.has(&Grant::Window) && !self.root => {
                    if let Some(owned) = self.children.get_mut(&key) {
                        owned.present = true;
                    }
                    cx.emit(SurfaceEvent::Present(child, cx.entity().downgrade(), key));
                    None
                }
                _ => Some(self.refused("show sessions in the window")),
            },
        };
        event.into_iter().collect()
    }
}

/// `from..to` of an editor's text became `len` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Changed {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) len: usize,
}

impl Changed {
    /// Where `at` is after it: in what was replaced, at its end.
    pub(super) fn moved(&self, at: usize) -> usize {
        if at <= self.from {
            at
        } else if at >= self.to {
            at + self.len - (self.to - self.from)
        } else {
            self.from + self.len
        }
    }
}

fn clock() -> Event {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs() as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    let offset = match unsafe { libc::localtime_r(&seconds, &mut local) }.is_null() {
        true => 0,
        false => (local.tm_gmtoff / 60) as i32,
    };
    Event::Clock { utc: since.as_millis() as u64, offset }
}

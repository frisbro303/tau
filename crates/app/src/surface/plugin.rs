//! Talking to its plugin: opening it, telling it what happens, and doing what it asks, moved
//! past what's been typed since it was told.

use super::*;

impl Surface {
    /// Its plugin's opened with what it saved, what it's given, and what it remembered.
    pub(super) fn opened(&mut self, saved: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let flags = tau_protocol::Flags {
            saved,
            props: self.props.clone(),
            grants: self.grants(),
            remembered: self.memory().and_then(|memory| std::fs::read_to_string(memory).ok()),
            openers: if self.root { vec![] } else { tau_host::sandboxed::openers() },
        };
        self.input(Input::Init(flags), window, cx);
    }

    pub(super) fn tell(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        self.input(Input::Update(msg), window, cx);
    }

    fn input(&mut self, input: Input, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.is_some() {
            return;
        }
        let (edited, closing, done) = match &input {
            Input::Update(Msg::Edited { field, from, to, text }) => (Some((field.clone(), Some(Changed { from: *from, to: *to, len: text.len() }))), false, false),
            Input::Update(Msg::Typed { field, .. }) => (Some((field.clone(), None)), false, false),
            Input::Update(Msg::Closing) => (None, true, false),
            Input::Update(Msg::Agent(_, Heard::Done { .. })) => (None, false, true),
            _ => (None, false, false),
        };
        let (sent, answer) = self.plugin.tell(input);
        if closing {
            self.closed = Some(sent);
        }
        if done {
            self.turn_end = Some(sent);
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

    /// What's been typed in editor `field` since `since` was told.
    fn typed_since(&self, field: &str, since: u64) -> impl Iterator<Item = &Changed> {
        self.unanswered.iter().filter(move |(sent, id, _)| *sent > since && id == field).filter_map(|(.., changed)| changed.as_ref())
    }

    /// What its plugin asks of an editor, answering `since`: moved past what's been typed since.
    pub(super) fn rebased(&self, cmd: Cmd, since: u64) -> Cmd {
        let moved = |id: &str, at| self.moved(id, at, since);
        match cmd {
            Cmd::Edit { id, from, to, text } => Cmd::Edit { from: moved(&id, from), to: moved(&id, to), id, text },
            Cmd::Select { id, from, to } => Cmd::Select { from: moved(&id, from), to: moved(&id, to), id },
            Cmd::Mark { id, marks } => {
                let marks = marks.into_iter().map(|mark| Mark { from: moved(&id, mark.from), to: moved(&id, mark.to), ..mark }).collect();
                Cmd::Mark { id, marks }
            }
            cmd => cmd,
        }
    }

    /// What its plugin answered: the world made to match how it is, what it asked for done,
    /// and what comes of it told.
    pub(super) fn answered(&mut self, answer: Answer, window: &mut Window, cx: &mut Context<Self>) {
        for skipped in &answer.skipped {
            inspect::noted(self.slot, skipped);
        }
        if !self.plugin.current(&answer) {
            return;
        }
        if let Some(saved) = answer.saved {
            // It keeps nothing now, after it had: what it had stays saved, and it's a new session.
            if saved.is_none() && self.saved.is_some() {
                self.session = None;
            }
            self.saved = saved;
        }
        let mut msgs = vec![];
        let mut crossed = vec![];
        for (since, step) in answer.steps {
            if let Some(view) = step.view {
                msgs.extend(self.apply(view, window, cx));
            }
            for cmd in step.cmds {
                let typed_in = |id: &str| self.unanswered.iter().any(|(sent, field, _)| *sent > since && field == id);
                match &cmd {
                    // A line set as it was before what's been typed since: what's typed stands,
                    // and its plugin's told it.
                    Cmd::SetField { id, .. } if typed_in(id) && matches!(self.fields.get(id).map(|f| &f.view), Some(View::Line(_))) => continue,
                    Cmd::Edit { id, .. } | Cmd::SetField { id, .. } if typed_in(id) && !crossed.contains(id) => crossed.push(id.clone()),
                    _ => {}
                }
                let cmd = self.rebased(cmd, since);
                msgs.extend(self.perform(cmd, window, cx));
            }
        }
        self.unanswered.retain(|(sent, ..)| *sent > answer.told);
        for msg in msgs {
            self.tell(msg, window, cx);
        }
        // Its plugin changed an editor's text as it was before what's been typed since: what's
        // typed will reach it as typed in the text without its change, so it's told the text
        // as it is now, whole, after that (as long as its copy, whatever went where).
        for field in crossed {
            if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&field) {
                let text = editor.read(cx).text().to_string();
                self.tell(Msg::Edited { field, from: 0, to: text.len(), text }, window, cx);
            }
        }
        if self.turn_end.is_some_and(|end| answer.told >= end) {
            self.turn_end = None;
            if !self.agents.working() {
                self.unseen = !self.shown;
                cx.emit(SurfaceEvent::Idle);
            }
        }
        if self.closed.is_some_and(|closed| answer.told >= closed) {
            (self.closed, self.ended) = (None, true);
            self.ended(cx);
        }
        self.sync(window, cx);
        cx.notify();
    }

    pub(super) fn perform(&mut self, cmd: Cmd, window: &mut Window, cx: &mut Context<Self>) -> Option<Msg> {
        match cmd {
            Cmd::Agent(id, command) => {
                let ticking = self.agents.working();
                let heard = self.agents.command(id, command);
                if !ticking && self.agents.working() {
                    self.tick(cx);
                }
                heard.map(|heard| Msg::Agent(id, heard))
            }
            Cmd::Send { to: To::Owner, body } => {
                if !self.root {
                    inspect::said(self.slot, self.owner_slot, &body);
                    cx.emit(SurfaceEvent::Message(body));
                }
                None
            }
            Cmd::Send { to: To::Child(id), body } => {
                let child = self.children.get(&id)?;
                let view = child.view.clone();
                match &child.presented {
                    // The manager's, to one another presents: closed, its owner's told.
                    Some((owner, at)) if body == Message::Close => {
                        let (owner, at) = (owner.clone(), at.clone());
                        owner.update(cx, |owner, cx| owner.end_child(&at, window, cx)).ok();
                    }
                    _ => {
                        inspect::said(self.slot, view.read(cx).slot, &body);
                        view.update(cx, |child, cx| child.tell(Msg::Owner(body), window, cx));
                    }
                }
                None
            }
            Cmd::Go(id) => {
                if let Some(child) = self.children.get(&id).filter(|child| child.present()) {
                    cx.emit(SurfaceEvent::Go(child.view.clone()));
                }
                None
            }
            Cmd::Ask(request) => self.ask(request, window, cx),
            Cmd::SetField { id, text } => {
                if let Some(field) = self.fields.get(&id) {
                    field.view.set_text(text, cx);
                }
                None
            }
            Cmd::Edit { id, from, to, text } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.edit(from, to, &text, cx));
                }
                None
            }
            Cmd::Select { id, from, to } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.select(from, to, cx));
                }
                None
            }
            Cmd::Mark { id, marks } => {
                if let Some(Field { view: View::Text(editor), .. }) = self.fields.get(&id) {
                    editor.update(cx, |editor, cx| editor.set_marks(marks, cx));
                }
                None
            }
            Cmd::FocusField(id) => {
                self.focus_field(&id, window, cx);
                None
            }
            Cmd::Scroll(scroll) => {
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
            Cmd::Pick(_) if !self.has(&Grant::Pick) => Some(self.refused("ask you to pick a file")),
            Cmd::Pick(pick) => {
                self.pick(pick, window, cx);
                None
            }
            Cmd::Read(path) => {
                let text = self.may_use(&path).and_then(|file| std::fs::read_to_string(file).map_err(|e| e.to_string()));
                Some(Msg::Read { path, text })
            }
            Cmd::Write { path, text } => {
                let done = self.may_use(&path).and_then(|file| write(&file, &text).map_err(|e| e.to_string()));
                Some(Msg::Wrote { path, done })
            }
            Cmd::List(path) => {
                let files = self.may_use(&path).and_then(|folder| files(&folder).map_err(|e| e.to_string()));
                Some(Msg::Files { path, files })
            }
            Cmd::Check { id, tag, source } => {
                let (send, found) = futures::channel::oneshot::channel();
                crate::typeset::check((self.slot, id.clone()), source, move |problems| drop(send.send(problems)));
                cx.spawn_in(window, async move |this, cx| {
                    if let Ok(problems) = found.await {
                        this.update_in(cx, |this, window, cx| this.tell(Msg::Checked { id, tag, problems }, window, cx)).ok();
                    }
                })
                .detach();
                None
            }
            Cmd::Copy(_) if !self.has(&Grant::Clipboard) => Some(self.refused("use the clipboard")),
            Cmd::Copy(text) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                None
            }
            Cmd::Remember(text) => {
                let memory = self.memory().ok_or_else(|| "there's nowhere to keep it".to_string());
                let kept = memory.and_then(|file| remember(&file, &text).map_err(|e| e.to_string()));
                kept.err().map(|why| Msg::Failed(format!("Couldn't remember that: {why}")))
            }
            Cmd::ListPlugins => Some(Msg::Plugins(match tau_host::plugins::ready() {
                Some(loaded) => tau_host::plugins::report(&loaded),
                None => "The plugins are still loading.".into(),
            })),
            Cmd::Inspect if !self.has(&Grant::Inspect) => Some(self.refused("see the tree")),
            Cmd::Inspect => Some(self.inspected(cx.entity_id(), cx)),
            Cmd::Save => self.save_session(cx).err().map(|why| Msg::Failed(format!("Couldn't save the conversation: {why}"))),
            Cmd::Wake { after, tag } => {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(after)).await;
                    this.update_in(cx, |this, window, cx| this.tell(Msg::Woke(tag), window, cx)).ok();
                })
                .detach();
                None
            }
        }
    }

    /// What's asked of the manager: the manager's own asks are done here; another's go up to it.
    fn ask(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) -> Option<Msg> {
        if !self.root {
            cx.emit(SurfaceEvent::Ask(request));
            return None;
        }
        match request {
            Request::Find | Request::Go(_) | Request::Relaunch => None,
            Request::ReloadPlugins => Some(self.reload_plugins(cx)),
            Request::Sessions => Some(Msg::Sessions(self.listed(cx))),
            Request::Commands => {
                let commands = self.commands(cx);
                let keys: Vec<String> = commands.iter().filter_map(|command| command.keys.clone()).collect();
                crate::keymap(cx, &keys);
                Some(Msg::Commands(commands))
            }
            Request::Restart(open) => {
                self.relaunch(open, window, cx);
                None
            }
            Request::Reload(id) => {
                if let Some(child) = self.children.get(&id).map(|child| child.view.clone()) {
                    child.update(cx, |child, cx| {
                        child.reload(window, cx);
                        child.show(window, cx);
                    });
                }
                None
            }
        }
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

pub(super) fn clock() -> Msg {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs() as libc::time_t;
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    let offset = match unsafe { libc::localtime_r(&seconds, &mut local) }.is_null() {
        true => 0,
        false => (local.tm_gmtoff / 60) as i32,
    };
    Msg::Clock { utc: since.as_millis() as u64, offset }
}

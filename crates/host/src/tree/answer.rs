//! What a plugin answered: the world made to match how it is, what it asked for done, and what
//! comes of it told. What's the screen's is handed out.

use tau_protocol::{Message, To};

use super::*;

impl Tree {
    pub(super) fn answered(&mut self, at: Id, answer: Answer) {
        for skipped in &answer.skipped {
            self.note(at, skipped);
        }
        let Some(instance) = self.instances.get_mut(&at) else { return };
        if !instance.runner.current(&answer) {
            return;
        }
        if let Some(saved) = answer.saved {
            // It keeps nothing now, after it had: what it had stays saved, and it's a new session.
            if saved.is_none() && instance.saved.is_some() {
                instance.session = None;
            }
            instance.saved = saved;
        }
        for (since, step) in answer.steps {
            if let Some(view) = step.view {
                self.apply(at, view);
            }
            for cmd in step.cmds {
                if let Some(msg) = self.perform(at, since, cmd) {
                    self.queue.push_back((at, msg));
                }
            }
        }
        self.out.push(Out::Answered { at, told: answer.told });
        let shown = self.is_shown(at);
        let Some(instance) = self.instances.get_mut(&at) else { return };
        if instance.turn_end.is_some_and(|end| answer.told >= end) {
            instance.turn_end = None;
            if !instance.agents.working() {
                instance.unseen = !shown;
            }
        }
        if instance.closed.is_some_and(|closed| answer.told >= closed) {
            (instance.closed, instance.ended) = (None, true);
        }
    }

    /// What it asked for, answering what it was told `since`: what answers, as a `Msg`.
    pub(super) fn perform(&mut self, at: Id, since: u64, cmd: Cmd) -> Option<Msg> {
        let screen = |tree: &mut Self, cmd| {
            tree.out.push(Out::Screen { at, since, cmd });
            None
        };
        match cmd {
            Cmd::SetField { ref id, ref text } => {
                if let Some(instance) = self.instances.get_mut(&at) {
                    instance.typed.insert(id.clone(), !text.is_empty());
                }
                screen(self, cmd)
            }
            Cmd::Edit { .. } | Cmd::Select { .. } | Cmd::Mark { .. } | Cmd::FocusField(_) | Cmd::Scroll(_) | Cmd::Check { .. } => screen(self, cmd),
            Cmd::Pick(_) if !self.has(at, &Grant::Pick) => Some(refused("ask you to pick a file")),
            Cmd::Copy(_) if !self.has(at, &Grant::Clipboard) => Some(refused("use the clipboard")),
            Cmd::Pick(_) | Cmd::Copy(_) => screen(self, cmd),
            Cmd::Agent(id, command) => {
                let heard = self.instances.get_mut(&at)?.agents.command(id, command);
                heard.map(|heard| Msg::Agent(id, heard))
            }
            Cmd::Send { to: To::Owner, body } => {
                let (owner, name) = self.instances.get(&at)?.owner.clone()?;
                self.said(at, owner, &body);
                self.queue.push_back((owner, Msg::Child { id: name, body }));
                None
            }
            Cmd::Send { to: To::Child(name), body } => {
                let child = self.instances.get(&at)?.children.get(&name)?;
                match child.presented.clone() {
                    // The manager's, to one another presents: closed, its owner's told.
                    Some((owner, there)) if body == Message::Close => self.end_child(owner, &there),
                    _ => {
                        let id = child.id;
                        self.said(at, id, &body);
                        self.queue.push_back((id, Msg::Owner(body)));
                    }
                }
                None
            }
            Cmd::Go(name) => {
                let child = self.instances.get(&at)?.children.get(&name).filter(|child| child.present())?.id;
                self.go(at, child);
                None
            }
            Cmd::Ask(request) if at != self.root => {
                self.asked(at, request);
                None
            }
            Cmd::Ask(request) => self.ask(request),
            Cmd::Read(path) => {
                let text = self.may_use(at, &path).and_then(|file| std::fs::read_to_string(file).map_err(|e| e.to_string()));
                Some(Msg::Read { path, text })
            }
            Cmd::Write { path, text } => {
                let done = self.may_use(at, &path).and_then(|file| powers::write(&file, &text).map_err(|e| e.to_string()));
                Some(Msg::Wrote { path, done })
            }
            Cmd::List(path) => {
                let files = self.may_use(at, &path).and_then(|folder| files(&folder).map_err(|e| e.to_string()));
                Some(Msg::Files { path, files })
            }
            Cmd::Remember(text) => {
                let memory = self.memory(at).ok_or_else(|| "there's nowhere to keep it".to_string());
                let kept = memory.and_then(|file| powers::remember(&file, &text).map_err(|e| e.to_string()));
                kept.err().map(|why| Msg::Failed(format!("Couldn't remember that: {why}")))
            }
            Cmd::ListPlugins => Some(Msg::Plugins(match crate::plugins::ready() {
                Some(loaded) => crate::plugins::report(&loaded),
                None => "The plugins are still loading.".into(),
            })),
            Cmd::Inspect if !self.has(at, &Grant::Inspect) => Some(refused("see the tree")),
            Cmd::Inspect => Some(self.inspected()),
            Cmd::Save => self.save_session(at).err().map(|why| Msg::Failed(format!("Couldn't save the conversation: {why}"))),
            Cmd::Wake { after, tag } => {
                let inbox = self.inbox.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(after));
                    inbox.send(Event::Woke(at, tag));
                });
                None
            }
        }
    }

    /// What the manager asks that only it may: done here.
    fn ask(&mut self, request: Request) -> Option<Msg> {
        match request {
            Request::Find | Request::Go(_) | Request::Relaunch => None,
            Request::ReloadPlugins => Some(self.reload_plugins()),
            Request::Sessions => Some(Msg::Sessions(self.listed())),
            Request::Commands => {
                let commands = self.commands();
                self.out.push(Out::Keys(commands.iter().filter_map(|command| command.keys.clone()).collect()));
                Some(Msg::Commands(commands))
            }
            Request::Restart(open) => {
                self.out.push(Out::Relaunch(open));
                None
            }
            Request::Reload(name) => {
                if let Some(child) = self.child(self.root, &name) {
                    self.reload(child);
                }
                None
            }
        }
    }
}

fn refused(what: &str) -> Msg {
    Msg::Failed(format!("It may not {what}: it hasn't been given that."))
}

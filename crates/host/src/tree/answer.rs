//! What a plugin answered: the world made to match how it is, what it asked for done, and what
//! comes of it told. What's the screen's is handed out.

use tau_protocol::{Command, Request, To};

use super::*;

impl Tree {
    /// Every session's jobs still running, and all of `at`'s own, a section each.
    pub(super) fn every_job(&self, at: Id) -> String {
        let mut sections: Vec<(bool, String, Vec<crate::jobs::Job>)> = self
            .instances
            .iter()
            .map(|(&id, instance)| {
                let mut jobs = instance.agents.all_jobs();
                if id != at {
                    jobs.retain(|job| job.ended.is_none());
                }
                (id != at, instance.description(), jobs)
            })
            .filter(|(_, _, jobs)| !jobs.is_empty())
            .collect();
        if sections.is_empty() {
            return "No background jobs.".into();
        }
        sections.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        sections
            .iter()
            .map(|(other, title, jobs)| {
                let head = if *other { title.clone() } else { format!("{title} (this session)") };
                let lines: Vec<String> = jobs.iter().map(|job| format!("  {}", job.line())).collect();
                format!("{head}\n{}", lines.join("\n"))
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    pub(super) fn answered(&mut self, at: Id, answer: Answer) {
        for skipped in &answer.skipped {
            eprintln!("tau: {} asked for what tau couldn't read: {skipped}", self.instances.get(&at).map_or("?", |instance| instance.plugin()));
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
            Cmd::FocusField(_) | Cmd::Scroll(_) | Cmd::Reveal { .. } | Cmd::ScrollIn { .. } | Cmd::Edit { .. } | Cmd::Select { .. } => screen(self, cmd),
            Cmd::Mark { id, mut marks } => {
                for mark in &mut marks {
                    if let tau_protocol::Look::Typeset { root: Some(root), .. } = &mut mark.look {
                        *root = tau_config::home(root).to_string_lossy().into_owned();
                    }
                }
                screen(self, Cmd::Mark { id, marks })
            }
            Cmd::Check { tag, source, root } => {
                let root = self.rooted(at, root);
                screen(self, Cmd::Check { tag, source, root })
            }
            Cmd::Complete { tag, source, at: cursor, root } => {
                let root = self.rooted(at, root);
                screen(self, Cmd::Complete { tag, source, at: cursor, root })
            }
            Cmd::Read(_) | Cmd::ReadBytes(_) | Cmd::Write { .. } | Cmd::Append { .. } | Cmd::List(_) if !self.has(at, &Grant::Files) => {
                Some(refused("read or write files"))
            }
            Cmd::Read(_) | Cmd::ReadBytes(_) | Cmd::Write { .. } | Cmd::Append { .. } | Cmd::List(_) => file(cmd),
            Cmd::Call { .. } if !self.has(at, &Grant::Files) => Some(refused("call plugins' tools")),
            Cmd::Call { tool, input } => {
                let inbox = self.inbox.clone();
                std::thread::spawn(move || {
                    let said = crate::plugins::call(&tool, &input, &std::sync::atomic::AtomicBool::new(false))
                        .map_or_else(|| Err(format!("there's no tool `{tool}`")), |(said, _)| said);
                    inbox.send(Event::Told(at, Msg::Called { tool, said }));
                });
                None
            }
            Cmd::Clock => Some(clock()),
            Cmd::Zone => Some(Msg::Zone(jiff::tz::TimeZone::try_system().ok().and_then(|zone| zone.iana_name().map(str::to_string)))),
            Cmd::Wake { after, tag } => {
                let inbox = self.inbox.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(after));
                    inbox.send(Event::Woke(at, tag));
                });
                None
            }
            Cmd::Copy(_) if !self.has(at, &Grant::Clipboard) => Some(refused("use the clipboard")),
            Cmd::Copy(_) => screen(self, cmd),
            Cmd::Agent(id, Command::Jobs) => Some(Msg::Agent(id, Heard::Jobs(self.every_job(at)))),
            Cmd::Agent(id, command) => {
                let heard = self.instances.get_mut(&at)?.agents.command(id, command);
                heard.map(|heard| Msg::Agent(id, heard))
            }
            Cmd::Send { to: To::Owner, body } => {
                let (owner, name) = self.instances.get(&at)?.owner.clone()?;
                self.queue.push_back((owner, Msg::Child { id: name, body }));
                None
            }
            Cmd::Send { to: To::Child(name), body } => {
                let child = self.instances.get(&at)?.children.get(&name)?.id;
                self.queue.push_back((child, Msg::Owner(body)));
                None
            }
            Cmd::Ask(request) if at == self.root => self.ask(request),
            Cmd::Ask(_) => Some(refused("ask what's the manager's")),
            Cmd::ListPlugins => Some(Msg::Plugins(match crate::plugins::ready() {
                Some(loaded) => crate::plugins::report(&loaded),
                None => "The plugins are still loading.".into(),
            })),
            Cmd::Start { plugin, props } => {
                self.queue.push_back((self.root, Msg::Start { plugin, props }));
                None
            }
            Cmd::Answer(_) => None,
            Cmd::Save => self.save_session(at).err().map(|why| Msg::Failed(format!("Couldn't save the conversation: {why}"))),
        }
    }

    fn rooted(&self, at: Id, root: Option<String>) -> Option<String> {
        root.filter(|_| self.has(at, &Grant::Files)).map(|root| tau_config::home(&root).to_string_lossy().into_owned())
    }

    /// What the manager asks of tau.
    fn ask(&mut self, request: Request) -> Option<Msg> {
        match request {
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

/// What's in `folder`, by name.
fn listed(folder: &std::path::Path) -> std::io::Result<Vec<tau_protocol::File>> {
    let mut files = vec![];
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let Ok(meta) = entry.metadata() else { continue };
        let modified = meta.modified().ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |since| since.as_millis() as u64);
        files.push(tau_protocol::File { name: entry.file_name().to_string_lossy().into_owned(), folder: meta.is_dir(), modified });
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// The time now, and how far ahead of UTC the local zone is.
fn clock() -> Msg {
    let utc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    let at = utc as libc::time_t;
    let found = !unsafe { libc::localtime_r(&at, &mut local) }.is_null();
    Msg::Clock { utc, offset: if found { (local.tm_gmtoff / 60) as i32 } else { 0 } }
}

fn file(cmd: Cmd) -> Option<Msg> {
    match cmd {
        Cmd::Read(path) => Some(Msg::Read { text: std::fs::read_to_string(tau_config::home(&path)).map_err(|e| e.to_string()), path }),
        Cmd::ReadBytes(path) => {
            use base64::Engine as _;
            let read = std::fs::read(tau_config::home(&path)).map_err(|e| e.to_string());
            Some(Msg::Bytes { base64: read.map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes)), path })
        }
        Cmd::Write { path, text } => {
            let file = tau_config::home(&path);
            let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, &text));
            Some(Msg::Wrote { done: done.map_err(|e| e.to_string()), path })
        }
        Cmd::Append { path, text } => {
            let file = tau_config::home(&path);
            let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
                use std::io::Write;
                std::fs::OpenOptions::new().create(true).append(true).open(&file)?.write_all(text.as_bytes())
            });
            Some(Msg::Wrote { done: done.map_err(|e| e.to_string()), path })
        }
        Cmd::List(path) => Some(Msg::Listed { files: listed(&tau_config::home(&path)).map_err(|e| e.to_string()), path }),
        _ => None,
    }
}

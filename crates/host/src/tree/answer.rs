//! What a plugin answered: the world made to match how it is, what it asked for done, and what
//! comes of it told. What's the screen's is handed out.

use tau_protocol::{Cmd, Msg, Request, To};

use super::running::Answer;
use super::{Event, Id, Out, Question, Tree};

impl Tree {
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
        let Some(instance) = self.instances.get_mut(&at) else { return };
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
            Cmd::Peek { .. } | Cmd::FocusField(_) | Cmd::Scroll(_) | Cmd::Reveal { .. } | Cmd::ScrollIn { .. } | Cmd::Edit { .. } | Cmd::Select { .. } => {
                screen(self, cmd)
            }
            Cmd::Mark { id, mut marks } => {
                for mark in &mut marks {
                    if let tau_protocol::Look::Typeset { root: Some(root), .. } = &mut mark.look {
                        *root = tau_config::home(root).to_string_lossy().into_owned();
                    }
                }
                screen(self, Cmd::Mark { id, marks })
            }
            Cmd::Use { call, command, input } => {
                self.use_as((at, call), at, command, input);
                None
            }
            Cmd::UseWithin { within, call, command, input } => {
                self.use_within(at, within, call, command, input);
                None
            }
            Cmd::Stop(call) => {
                self.stop_call(at, call);
                None
            }
            Cmd::Reply { call, part } => {
                self.replied(at, call, part);
                None
            }
            Cmd::Tell { caller, msg } => {
                self.tell_caller(at, caller, *msg);
                None
            }
            Cmd::Doing { caller, doing } => {
                self.doing(at, caller, doing);
                None
            }
            Cmd::Keep { caller, value } => {
                self.keep(at, caller, value);
                None
            }
            Cmd::Ask { tag, question, detail, choices } => {
                self.questions.push(Question { at, tag: Some(tag), question, detail: detail.map(|detail| *detail), choices });
                self.out.push(Out::Asked);
                None
            }
            Cmd::Unask(tag) => {
                self.questions.retain(|question| !(question.at == at && question.tag == Some(tag)));
                self.out.push(Out::Asked);
                None
            }
            Cmd::Clock => Some(clock()),
            Cmd::Zone => Some(Msg::Zone(jiff::tz::TimeZone::try_system().ok().and_then(|zone| zone.iana_name().map(str::to_string)))),
            Cmd::Wake { after: 0, tag } => Some(Msg::Woke(tag)),
            Cmd::Wake { after, tag } => {
                let inbox = self.inbox.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(after));
                    inbox.send(Event::Woke(at, tag));
                });
                None
            }
            Cmd::Copy(_) => screen(self, cmd),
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
            Cmd::Manage(request) if at == self.root => self.manage(request),
            Cmd::Manage(_) => Some(Msg::Failed("Only the manager manages tau.".into())),
            Cmd::Start { plugin, props, show } => {
                self.queue.push_back((self.root, Msg::Start { plugin, props, show }));
                None
            }
            Cmd::Save => self.save_session(at).err().map(|why| Msg::Failed(format!("Couldn't save the conversation: {why}"))),
        }
    }

    /// What the manager asks of tau.
    fn manage(&mut self, request: Request) -> Option<Msg> {
        match request {
            Request::ReloadPlugins => Some(self.reload_plugins()),
            Request::Sessions => Some(Msg::Sessions(self.listed())),
            Request::Entries => {
                let entries = self.entries();
                self.out.push(Out::Keys(entries.iter().filter_map(|entry| entry.keys.clone()).collect()));
                Some(Msg::Entries(entries))
            }
            Request::Plugins => Some(Msg::Plugins(match crate::plugins::ready() {
                Some(loaded) => crate::plugins::report(&loaded),
                None => "The plugins are still loading.".into(),
            })),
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

/// The time now, and how far ahead of UTC the local zone is.
fn clock() -> Msg {
    let utc = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() as i64);
    let mut local: libc::tm = unsafe { std::mem::zeroed() };
    let at = utc as libc::time_t;
    let found = !unsafe { libc::localtime_r(&at, &mut local) }.is_null();
    Msg::Clock { utc, offset: if found { (local.tm_gmtoff / 60) as i32 } else { 0 } }
}

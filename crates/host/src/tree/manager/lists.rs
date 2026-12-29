use tau_protocol::{Cmd, Listed, Message, Offered, Open, Request, Target, To};

use super::{Manager, Own, keys_of, pretty, reload_plugins};

/// How many rows a list shows at once; ⌃U and ⌃D move half as many.
pub(super) const ROWS: usize = 12;

/// How many sessions the finder lists.
pub(super) const FOUND: usize = 10;

/// What a row of a list is for: a session to go to or start, or one of tau's own commands.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Pick {
    Go(Target),
    Relaunch,
    ReloadPlugins,
    Do(String, String),
    Run(Offered),
    ReloadShown,
    Own(Own),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub(super) pick: Pick,
    pub(super) description: String,
    pub(super) about: String,
}

impl From<Listed> for Row {
    fn from(listed: Listed) -> Self {
        Row { pick: Pick::Go(listed.target), description: listed.description, about: listed.about }
    }
}

fn own_commands() -> Vec<Row> {
    let row = |pick, description: &str, about: &str| Row { pick, description: description.into(), about: about.into() };
    vec![
        row(Pick::Own(Own::Find), "Find a session", &keys_of(Own::Find)),
        row(Pick::Own(Own::Close), "Close this session", &keys_of(Own::Close)),
        row(Pick::Relaunch, "Relaunch Tau", "from its app as it is now, the sessions open reopened"),
        row(Pick::ReloadPlugins, "Reload plugins", "from their builds, each instance once it's idle"),
        row(Pick::ReloadShown, "Reload this session's plugin", "at once, from its file as it is now"),
    ]
}

#[derive(Default)]
pub(super) struct List {
    pub(super) finding: bool,
    pub(super) commands: bool,
    pub(super) picked: usize,
    pub(super) typed: String,
    /// What's saved and not open: told by tau.
    pub(super) more: Vec<Listed>,
}

impl Manager {
    pub(super) fn find(&mut self, out: &mut Vec<Cmd>) {
        self.list = Some(List { finding: true, ..List::default() });
        out.push(Cmd::Manage(Request::Sessions));
    }

    /// The rows of the list that's open: the open sessions while switching; while finding, the
    /// others open, then the one shown, then what tau listed, the ten matching what's typed best.
    pub(super) fn rows(&self) -> Vec<Row> {
        let Some(list) = &self.list else { return vec![] };
        if list.commands {
            let shown = self.order.first().cloned();
            let theirs = shown.and_then(|id| Some((id.clone(), self.presence(&id)?))).into_iter().flat_map(|(id, presence)| {
                presence.actions.iter().map(move |action| Row {
                    pick: Pick::Do(id.clone(), action.id.clone()),
                    description: action.name.clone(),
                    about: action.about.clone(),
                })
            });
            let offered = self.offered.iter().map(|offered| Row {
                pick: Pick::Run(offered.clone()),
                description: offered.name.clone(),
                about: offered.keys.as_deref().map(pretty).unwrap_or_else(|| offered.about.clone()),
            });
            let all: Vec<Row> = theirs.chain(offered).chain(own_commands()).collect();
            let descriptions: Vec<&str> = all.iter().map(|row| row.description.as_str()).collect();
            return matching(&descriptions, &list.typed).into_iter().map(|ix| all[ix].clone()).collect();
        }
        let state = |o: &Open| {
            if o.working {
                "working…"
            } else if o.waiting {
                "waiting for you"
            } else {
                "open"
            }
        };
        let row = |id: &str, about: &str| {
            let o = self.get(id)?;
            Some(Row { pick: Pick::Go(Target::Open(id.into())), description: o.description.clone(), about: about.into() })
        };
        if !list.finding {
            let loading = |id: &String| {
                let plugin = self.sessions.iter().find(|session| session.id == *id).map(|session| session.plugin.as_str()).filter(|plugin| !plugin.is_empty());
                let description = plugin.map_or("A session".to_string(), |plugin| plugin[..1].to_uppercase() + &plugin[1..]);
                Row { pick: Pick::Go(Target::Open(id.clone())), description, about: "loading…".into() }
            };
            let shown = self.order.first();
            return self
                .order
                .iter()
                .map(|id| match self.get(id) {
                    Some(o) => row(id, if Some(id) == shown { "this one" } else { state(o) }).unwrap_or_else(|| loading(id)),
                    None => loading(id),
                })
                .collect();
        }
        let others = self.order.iter().skip(1).filter(|id| !self.passing(id)).filter_map(|id| row(id, state(self.get(id)?)));
        let this = self.order.first().filter(|id| !self.passing(id)).and_then(|id| row(id, "this one"));
        let saved = list.more.iter().filter(|listed| !matches!(listed.target, Target::New(_))).cloned().map(Row::from);
        let all: Vec<Row> = others.chain(this).chain(saved).collect();
        let descriptions: Vec<&str> = all.iter().map(|l| l.description.as_str()).collect();
        matching(&descriptions, &list.typed).into_iter().take(FOUND).map(|ix| all[ix].clone()).collect()
    }

    pub(super) fn take(&mut self, picked: usize, out: &mut Vec<Cmd>) {
        let Some(row) = self.rows().into_iter().nth(picked) else { return };
        self.list = None;
        match row.pick {
            Pick::Go(target) => self.go(target),
            Pick::Relaunch => self.relaunch(out),
            Pick::ReloadPlugins => reload_plugins(out),
            Pick::Do(id, action) => out.push(Cmd::Send { to: To::Child(id), body: Message::Do(action) }),
            Pick::Run(offered) => self.run(offered),
            Pick::ReloadShown => {
                if let Some(id) = self.order.first() {
                    out.push(Cmd::Manage(Request::Reload(id.clone())));
                }
            }
            Pick::Own(own) => self.own(own, out),
        }
    }
}

/// Which of `all` have what's `typed` in them: as it is first, then its letters in order;
/// each group in the order given.
pub(super) fn matching(all: &[&str], typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let mut found: Vec<(u8, usize)> = all.iter().enumerate().filter_map(|(ix, d)| Some((rank(&d.to_lowercase(), &typed)?, ix))).collect();
    found.sort();
    found.into_iter().map(|(_, ix)| ix).collect()
}

fn rank(description: &str, typed: &str) -> Option<u8> {
    if description.contains(typed) {
        return Some(0);
    }
    let mut letters = description.chars();
    typed.chars().filter(|c| !c.is_whitespace()).all(|c| letters.any(|l| l == c)).then_some(1)
}

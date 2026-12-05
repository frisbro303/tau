#[cfg(target_arch = "wasm32")]
mod guest;

pub mod guide;
pub mod ics;
pub mod time;

use std::collections::{BTreeMap, BTreeSet};

use ics::{Event as Entry, Occurrence, Status};
use tau_protocol::{Action, Effect, Event, Fill, Frame, Grant, Key, Message, Node, Peer, Pick, Plugin, Presence, Round, Shortcut, Target, Text, Tone};
use time::{DAY, clock, day_of, monday, relative};

pub const HOME: &str = "~/.tau/calendar";
pub const SHORTCUT: &str = "cmd-e";
pub const AHEAD: i64 = 14;
pub const SOON_MINUTES: i64 = 15;
const TICK: u64 = 30_000;

pub const ORGANIZE: &str = "Organize my calendar, as the calendar skill says: go through my mail since you last did, and put on it what belongs there, as proposals for me to accept.";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum View {
    #[default]
    Agenda,
    Week,
}

#[derive(Default)]
pub struct Calendar {
    root: Option<String>,
    clock: Option<(i64, u64, i32)>,
    texts: BTreeMap<String, String>,
    pending: BTreeSet<String>,
    listing: bool,
    stale: bool,
    missing: bool,
    events: Vec<Entry>,
    broken: Vec<String>,
    view: View,
    first: Option<i64>,
    picked: Option<(String, i64)>,
    open: bool,
    removing: bool,
    chat: Option<u64>,
    starting_chat: bool,
    queued: Vec<String>,
    told: Option<String>,
    failed: Option<String>,
    shown: Vec<Node>,
    laid: Option<Node>,
}

impl Plugin for Calendar {
    fn name(&self) -> &str {
        "calendar"
    }

    fn save(&self) -> Option<String> {
        Some(serde_json::json!({ "view": if self.view == View::Week { "week" } else { "agenda" } }).to_string())
    }

    fn handle(&mut self, event: Event, now: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Opened { saved } => {
                if saved.and_then(|saved| serde_json::from_str::<serde_json::Value>(&saved).ok()).is_some_and(|saved| saved["view"] == "week") {
                    self.view = View::Week;
                }
                out.extend([Effect::Describe("Calendar".into()), Effect::Save, Effect::Wake { after: TICK, tag: "tick".into() }]);
            }
            Event::Woke(tag) if tag == "tick" => out.push(Effect::Wake { after: TICK, tag: "tick".into() }),
            Event::Clock { utc, offset } => {
                let moved = self.clock.is_none_or(|(_, _, had)| had != offset);
                self.clock = Some((utc as i64, now, offset));
                if moved {
                    self.rebuild();
                }
            }
            Event::Recalled(root) => self.open_root(root.filter(|root| !root.trim().is_empty()).unwrap_or_else(|| HOME.into()), &mut out),
            Event::Picked(Some(root)) => {
                out.push(Effect::Remember(root.clone()));
                self.open_root(root, &mut out);
            }
            Event::Files { path, files } if Some(&path) == self.root.as_ref() => self.listed(files, &mut out),
            Event::Read { path, text } if self.pending.contains(&path) => {
                self.pending.remove(&path);
                if let Ok(text) = text {
                    self.texts.insert(path, text);
                }
                if self.pending.is_empty() {
                    self.listing = false;
                    self.rebuild();
                }
            }
            Event::Changed(path) if Some(&path) == self.root.as_ref() => self.stale = true,
            Event::Wrote { path, done: Err(why) } => self.failed = Some(format!("Couldn't save {path}: {why}")),
            Event::Open(owned) => {
                self.chat = owned.iter().find(|owned| owned.plugin == "chat").map(|owned| owned.key);
                self.told = None;
            }
            Event::Started(key) if self.starting_chat => {
                self.starting_chat = false;
                self.chat = Some(key);
                self.told = None;
                let grants = [Grant::Models, Grant::Tools, Grant::Files("/".into()), Grant::Pick, Grant::Clipboard, Grant::Window];
                out.extend(grants.into_iter().map(|grant| Effect::Grant { to: key, grant }));
                out.push(Effect::Send { to: Peer::Child(key), body: Message::Do("title Calendar: organizer".into()) });
                self.show_chat(key, &mut out);
            }
            Event::Ended(key) if self.chat == Some(key) => self.chat = None,
            Event::Pressed(what) => self.pressed(&what, now, &mut out),
            Event::Message { from: Peer::Owner, body: Message::Do(what) } => self.pressed(&what, now, &mut out),
            Event::Key { field: None, key } => self.key(key, now, &mut out),
            Event::Failed(why) => self.failed = Some(why),
            _ => {}
        }
        if self.stale && !self.listing {
            self.stale = false;
            self.reload(&mut out);
        }
        self.render(now, &mut out);
        out
    }
}

impl Calendar {
    fn offset(&self) -> i32 {
        self.clock.map_or(0, |(_, _, offset)| offset)
    }

    pub fn wall(&self, now: u64) -> Option<i64> {
        let (utc, at, offset) = self.clock?;
        Some((utc + now.saturating_sub(at) as i64).div_euclid(1000) + offset as i64 * 60)
    }

    fn today(&self, now: u64) -> i64 {
        self.wall(now).map_or(0, day_of)
    }

    fn open_root(&mut self, root: String, out: &mut Vec<Effect>) {
        if let Some(old) = self.root.replace(root.clone()) {
            out.push(Effect::Unwatch(old));
        }
        out.push(Effect::Watch(root));
        self.texts.clear();
        self.reload(out);
    }

    fn reload(&mut self, out: &mut Vec<Effect>) {
        let Some(root) = &self.root else { return };
        self.listing = true;
        out.push(Effect::List(root.clone()));
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.root.as_deref().unwrap_or(HOME).trim_end_matches('/'))
    }

    fn listed(&mut self, files: Result<Vec<String>, String>, out: &mut Vec<Effect>) {
        let names: Vec<String> = match files {
            Ok(names) => {
                self.missing = false;
                names.into_iter().filter(|name| name.to_ascii_lowercase().ends_with(".ics") && !name.starts_with('.')).collect()
            }
            Err(_) => {
                self.missing = true;
                vec![]
            }
        };
        let paths: BTreeSet<String> = names.iter().map(|name| self.path(name)).collect();
        self.texts.retain(|path, _| paths.contains(path));
        self.pending = paths.clone();
        out.extend(paths.into_iter().map(Effect::Read));
        if self.pending.is_empty() {
            self.listing = false;
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        let offset = self.offset();
        self.events.clear();
        self.broken.clear();
        for (path, text) in &self.texts {
            let found = ics::parse(path, text, offset);
            if found.is_empty() {
                self.broken.push(path.rsplit('/').next().unwrap_or(path).to_string());
            }
            self.events.extend(found);
        }
        ics::link_overrides(&mut self.events);
    }

    fn range(&self, now: u64) -> (i64, i64) {
        let first = self.first.unwrap_or_else(|| self.today(now));
        match self.view {
            View::Agenda => (first, first + AHEAD),
            View::Week => (monday(first), monday(first) + 7),
        }
    }

    pub fn occurrences(&self, from_day: i64, to_day: i64) -> Vec<Occurrence> {
        let mut all: Vec<Occurrence> = self
            .events
            .iter()
            .enumerate()
            .filter(|(_, event)| event.status != Status::Cancelled)
            .flat_map(|(index, event)| {
                ics::starts(event, from_day * DAY, to_day * DAY).into_iter().map(move |start| Occurrence { event: index, start, end: start + (event.end - event.start) })
            })
            .collect();
        all.sort_by_key(|o| (o.start.div_euclid(DAY), !self.events[o.event].all_day, o.start, o.end));
        all
    }

    fn shown(&self, now: u64) -> Vec<Occurrence> {
        let (from, to) = self.range(now);
        self.occurrences(from, to)
    }

    fn key_of(&self, occurrence: &Occurrence) -> (String, i64) {
        (self.events[occurrence.event].uid.clone(), occurrence.start)
    }

    fn picked(&self, now: u64) -> Option<Occurrence> {
        let (uid, start) = self.picked.as_ref()?;
        self.shown(now).into_iter().find(|o| self.events[o.event].uid == *uid && o.start == *start)
    }

    fn proposals(&self, now: u64) -> Vec<Occurrence> {
        let today = self.today(now);
        let wall = self.wall(now).unwrap_or(0);
        self.occurrences(today, today + 366).into_iter().filter(|o| self.events[o.event].status == Status::Tentative && o.end.max(o.start + 1) > wall).collect()
    }

    fn step(&mut self, by: i64, now: u64) {
        let shown = self.shown(now);
        if shown.is_empty() {
            return;
        }
        let at = self.picked.as_ref().and_then(|picked| shown.iter().position(|o| self.key_of(o) == *picked));
        let wall = self.wall(now).unwrap_or(0);
        let next = match at {
            Some(at) => (at as i64 + by).clamp(0, shown.len() as i64 - 1) as usize,
            None => shown.iter().position(|o| o.end > wall).unwrap_or(0),
        };
        self.picked = Some(self.key_of(&shown[next]));
        self.removing = false;
    }

    fn move_by(&mut self, days: i64, now: u64) {
        let first = self.first.unwrap_or_else(|| self.today(now));
        self.first = Some(first + days);
        self.picked = None;
        self.open = false;
    }

    fn next_proposal(&mut self, now: u64) {
        let proposals = self.proposals(now);
        let after = self.picked.as_ref().map(|(_, start)| *start);
        let Some(next) = proposals.iter().find(|o| after.is_none_or(|after| o.start > after)).or(proposals.first()) else { return };
        let day = day_of(next.start);
        let (from, to) = self.range(now);
        if day < from || day >= to {
            self.first = Some(if self.view == View::Week { day } else { day.max(self.today(now)) });
        }
        self.picked = Some(self.key_of(next));
        self.open = true;
    }

    fn key(&mut self, key: Key, now: u64, out: &mut Vec<Effect>) {
        if self.removing {
            self.removing = false;
            if key == Key::Char('x') {
                self.set_status(Status::Cancelled, now, out);
            }
            return;
        }
        match key {
            Key::Down | Key::Char('j') => self.step(1, now),
            Key::Up | Key::Char('k') => self.step(-1, now),
            Key::Right | Key::Char('l') => self.move_by(7, now),
            Key::Left | Key::Char('h') => self.move_by(-7, now),
            Key::Char('t') => self.pressed("today", now, out),
            Key::Char('w') => self.pressed("view", now, out),
            Key::Enter | Key::Char(' ') if self.picked.is_some() => self.open = !self.open,
            Key::Escape if self.open => self.open = false,
            Key::Escape => self.picked = None,
            Key::Char('y') => self.set_status(Status::Confirmed, now, out),
            Key::Char('Y') => self.pressed("accept-all", now, out),
            Key::Char('n') => self.next_proposal(now),
            Key::Char('x') => match self.picked(now).map(|o| self.events[o.event].status) {
                Some(Status::Tentative) => self.set_status(Status::Cancelled, now, out),
                Some(_) => self.removing = true,
                None => {}
            },
            Key::Char('o') => self.pressed("organize", now, out),
            Key::Char('?') => self.pressed("ask", now, out),
            _ => {}
        }
    }

    fn pressed(&mut self, what: &str, now: u64, out: &mut Vec<Effect>) {
        if let Some(key) = what.strip_prefix("pick:") {
            if let Some((start, uid)) = key.split_once(':')
                && let Ok(start) = start.parse()
            {
                let picked = Some((uid.to_string(), start));
                self.open = self.picked != picked || !self.open;
                self.picked = picked;
            }
            return;
        }
        match what {
            "today" => {
                self.first = None;
                self.picked = None;
                self.open = false;
            }
            "view" => {
                self.view = if self.view == View::Week { View::Agenda } else { View::Week };
                out.push(Effect::Save);
            }
            "organize" => self.to_chat(Some(ORGANIZE.into()), out),
            "ask" => self.to_chat(None, out),
            "accept" => self.set_status(Status::Confirmed, now, out),
            "decline" => self.set_status(Status::Cancelled, now, out),
            "next-proposal" => self.next_proposal(now),
            "accept-all" => {
                let uids: BTreeSet<String> = self.proposals(now).iter().map(|o| self.events[o.event].uid.clone()).collect();
                for uid in uids {
                    self.write_status(&uid, Status::Confirmed, out);
                }
                self.rebuild();
            }
            "folder" => out.push(Effect::Pick(Pick::Folder)),
            _ => {}
        }
    }

    fn set_status(&mut self, status: Status, now: u64, out: &mut Vec<Effect>) {
        let Some(picked) = self.picked(now) else { return };
        let uid = self.events[picked.event].uid.clone();
        if self.write_status(&uid, status, out) {
            self.rebuild();
            if status == Status::Cancelled {
                self.picked = None;
                self.open = false;
            }
        }
    }

    fn write_status(&mut self, uid: &str, status: Status, out: &mut Vec<Effect>) -> bool {
        let Some(file) = self.events.iter().find(|event| event.uid == uid && event.recurrence.is_none()).map(|event| event.file.clone()) else { return false };
        let Some(changed) = self.texts.get(&file).and_then(|text| ics::set_status(text, uid, status)) else { return false };
        self.texts.insert(file.clone(), changed.clone());
        out.push(Effect::Write { path: file, text: changed });
        true
    }

    fn to_chat(&mut self, said: Option<String>, out: &mut Vec<Effect>) {
        self.queued.extend(said);
        match self.chat {
            Some(key) => self.show_chat(key, out),
            None if self.starting_chat => {}
            None => {
                self.starting_chat = true;
                out.push(Effect::Start(Target::New("chat".into())));
            }
        }
    }

    fn show_chat(&mut self, key: u64, out: &mut Vec<Effect>) {
        out.extend([Effect::Present(key), Effect::Send { to: Peer::Owner, body: Message::Go(Target::Open(key)) }]);
        if self.told.is_none() {
            return;
        }
        for said in self.queued.drain(..) {
            out.push(Effect::Send { to: Peer::Child(key), body: Message::Text(said) });
        }
    }

    fn context(&self, now: u64) -> String {
        let today = self.today(now);
        let root = self.root.as_deref().unwrap_or(HOME);
        let mut said = format!(
            "The user's calendar is the .ics files in {root} (the calendar skill has the format). Today is {}. Their time zone is UTC{:+}:{:02}.\n",
            relative(today, today),
            self.offset() / 60,
            self.offset().abs() % 60
        );
        let describe = |o: &Occurrence| {
            let event = &self.events[o.event];
            let when = if event.all_day { format!("{} (all day)", time::iso(day_of(o.start))) } else { format!("{}–{}", time::iso_time(o.start), clock(o.end)) };
            let status = if event.status == Status::Tentative { " [proposed, not yet accepted]" } else { "" };
            format!("- {when} {}{status} (uid {}, {})", event.summary, event.uid, event.file.rsplit('/').next().unwrap_or(&event.file))
        };
        let coming: Vec<String> = self.occurrences(today, today + AHEAD).iter().map(describe).collect();
        match coming.is_empty() {
            true => said.push_str("Nothing is on it in the next two weeks.\n"),
            false => said.push_str(&format!("The next two weeks:\n{}\n", coming.join("\n"))),
        }
        if let Some((uid, start)) = &self.picked
            && let Some(event) = self.events.iter().find(|event| event.uid == *uid)
        {
            said.push_str(&format!("The user has picked {} at {} in the calendar: what they ask may be about it.\n", event.summary, time::iso_time(*start)));
        }
        if !self.broken.is_empty() {
            said.push_str(&format!("These files have no event the calendar could read: {}.\n", self.broken.join(", ")));
        }
        said
    }

    fn actions(&self, now: u64) -> Vec<Action> {
        let action = |id: &str, name: &str, about: &str| Action { id: id.into(), name: name.into(), about: about.into() };
        let mut all = vec![action("organize", "Organize: go through mail for the calendar", "o"), action("ask", "Ask the organizer", "?")];
        if !self.proposals(now).is_empty() {
            all.push(action("next-proposal", "Next proposed event", "n"));
            all.push(action("accept-all", "Accept every proposed event", "Y"));
        }
        all.push(action("today", "Go to today", "t"));
        all.push(match self.view {
            View::Agenda => action("view", "Show the week", "w"),
            View::Week => action("view", "Show the agenda", "w"),
        });
        all.push(action("folder", "Keep the calendar in another folder…", ""));
        all
    }

    fn presence(&self, now: u64) -> Presence {
        let mut presence = Presence { actions: self.actions(now), shortcut: Some(Shortcut { keys: SHORTCUT.into(), name: "Calendar".into() }), ..Presence::default() };
        let Some(wall) = self.wall(now) else { return presence };
        let today = day_of(wall);
        let timed: Vec<Occurrence> =
            self.occurrences(today, today + 2).into_iter().filter(|o| self.events[o.event].status == Status::Confirmed && !self.events[o.event].all_day && o.end > wall).collect();
        let soon = |o: &Occurrence| (o.start - wall).div_euclid(60);
        let now_on = timed.iter().find(|o| o.start <= wall);
        let next = timed.iter().find(|o| o.start > wall && o.start - wall < DAY);
        let (said, tone) = match (now_on, next) {
            (_, Some(next)) if soon(next) < SOON_MINUTES => (format!("{} in {}", self.events[next.event].summary, time::span(soon(next))), Tone::Accent),
            (Some(on), _) => (format!("Now: {}, till {}", self.events[on.event].summary, clock(on.end)), Tone::Accent),
            (None, Some(next)) if day_of(next.start) == today => (format!("{} at {}", self.events[next.event].summary, clock(next.start)), Tone::Muted),
            (None, Some(next)) => (format!("{} tomorrow at {}", self.events[next.event].summary, clock(next.start)), Tone::Dim),
            (None, None) => ("nothing coming up".into(), Tone::Dim),
        };
        presence.status = Some(text(&said, tone, true));
        let proposed = self.proposals(now).len();
        presence.notice = match next.filter(|next| soon(next) < SOON_MINUTES) {
            Some(next) => Some(format!("{} in {}", self.events[next.event].summary, time::span(soon(next)))),
            None if proposed > 0 => Some(format!("{proposed} proposed {}", if proposed == 1 { "event" } else { "events" })),
            None => None,
        };
        presence
    }

    fn render(&mut self, now: u64, out: &mut Vec<Effect>) {
        out.push(Effect::Send { to: Peer::Owner, body: Message::Presence(self.presence(now)) });
        if let Some(chat) = self.chat
            && self.clock.is_some()
            && !self.listing
        {
            let context = self.context(now);
            if self.told.as_ref() != Some(&context) {
                let about = "The user's calendar, in tau's Calendar session: what they ask is likely about it.".to_string();
                out.push(Effect::Send { to: Peer::Child(chat), body: Message::Context { tag: "calendar".into(), about, text: context.clone(), alone: true } });
                self.told = Some(context);
            }
            for said in self.queued.drain(..) {
                out.push(Effect::Send { to: Peer::Child(chat), body: Message::Text(said) });
            }
        }
        let laid = layout(self.bar(now));
        if self.laid.as_ref() != Some(&laid) {
            out.push(Effect::Layout(laid.clone()));
            self.laid = Some(laid);
        }
        let blocks = self.view(now);
        if blocks.len() < self.shown.len() {
            out.push(Effect::Clear);
            self.shown.clear();
        }
        for (at, node) in blocks.into_iter().enumerate() {
            if self.shown.get(at) != Some(&node) {
                out.push(Effect::Show { block: at as u64, node: node.clone(), growing: false });
                match self.shown.get_mut(at) {
                    Some(shown) => *shown = node,
                    None => self.shown.push(node),
                }
            }
        }
    }

    fn bar(&self, now: u64) -> Node {
        let keys = match (self.removing, self.picked(now).map(|o| self.events[o.event].status)) {
            (true, _) => "x again removes it from the calendar · any other key keeps it",
            (false, Some(Status::Tentative)) => "y accept · x decline · n next proposed · ↵ details · j/k pick · o organize · ? ask",
            (false, Some(_)) => "↵ details · x remove · j/k pick · h/l week · t today · w view · o organize · ? ask",
            (false, None) => "j/k pick · h/l week · t today · w view · n proposed · o organize · ? ask",
        };
        let mut children = vec![Node::Text(Text { text: keys.into(), tone: Some(Tone::Dim), small: true, grow: true, ..Text::default() })];
        if !self.proposals(now).is_empty() {
            children.push(button("Accept all", "accept-all"));
        }
        children.push(button("Organize", "organize"));
        Node::Frame(Frame { children: vec![Node::Row { children, gap: 12, center: true }], fill: Some(Fill::Surface), pad: (16, 6), ..Frame::default() })
    }

    fn view(&self, now: u64) -> Vec<Node> {
        let mut blocks = vec![];
        if let Some(why) = &self.failed {
            blocks.push(framed(vec![text(why, Tone::Danger, true)]));
        }
        let Some(wall) = self.wall(now).filter(|_| self.root.is_some()) else {
            blocks.push(framed(vec![text("Reading the calendar…", Tone::Dim, true)]));
            return blocks;
        };
        let today = day_of(wall);
        let (from, to) = self.range(now);
        let mut head = vec![Node::Text(Text { text: time::month_title(from), bold: true, size: Some(18), grow: true, ..Text::default() })];
        let proposed = self.proposals(now).len();
        if proposed > 0 {
            let said = format!("{proposed} proposed by the organizer · n to see {}", if proposed == 1 { "it" } else { "them" });
            head.push(Node::Frame(Frame { children: vec![text(&said, Tone::Warning, true)], press: Some("next-proposal".into()), ..Frame::default() }));
        }
        let mut header = vec![Node::Row { children: head, gap: 12, center: true }];
        if self.missing {
            header.push(text(&format!("No calendar yet in {}: o has the organizer start one.", self.root.as_deref().unwrap_or(HOME)), Tone::Muted, true));
        }
        if !self.broken.is_empty() {
            header.push(text(&format!("Couldn't read an event in {}", self.broken.join(", ")), Tone::Warning, true));
        }
        blocks.push(framed(header));
        let shown = self.occurrences(from, to);
        let picked = self.picked(now);
        match self.view {
            View::Agenda => {
                for day in from..to {
                    let on: Vec<&Occurrence> = shown.iter().filter(|o| day_of(o.start) == day || (o.start < day * DAY && o.end > day * DAY && day == from)).collect();
                    if on.is_empty() && day != today {
                        continue;
                    }
                    let title = Node::Text(Text { text: relative(day, today), bold: true, tone: Some(if day == today { Tone::Accent } else { Tone::Foreground }), ..Text::default() });
                    let mut children = vec![title];
                    if on.is_empty() {
                        children.push(text("Nothing on", Tone::Dim, true));
                    }
                    children.extend(on.into_iter().map(|o| self.agenda_row(o, picked.as_ref() == Some(o), wall)));
                    blocks.push(Node::Frame(Frame { children, pad: (16, 6), gap: 4, ..Frame::default() }));
                }
                if shown.is_empty() {
                    blocks.push(framed(vec![text("Nothing in these two weeks. o has the organizer go through your mail for what's coming.", Tone::Muted, true)]));
                }
            }
            View::Week => {
                let columns: Vec<Node> = (from..to).map(|day| self.week_column(day, today, &shown, picked.as_ref(), wall)).collect();
                blocks.push(Node::Frame(Frame { children: vec![Node::Row { children: columns, gap: 6, center: false }], pad: (16, 6), ..Frame::default() }));
                if let Some(o) = &picked {
                    blocks.push(Node::Frame(Frame { children: vec![self.agenda_row(o, true, wall)], pad: (16, 6), ..Frame::default() }));
                }
            }
        }
        blocks
    }

    fn when(&self, o: &Occurrence) -> String {
        let event = &self.events[o.event];
        let days = day_of(o.end - 1) - day_of(o.start);
        match (event.all_day, days) {
            (true, 0) => "all day".into(),
            (true, _) => format!("till {}", time::date(day_of(o.end - 1))),
            (false, 0) if o.end == o.start => clock(o.start),
            (false, 0) => format!("{}–{}", clock(o.start), clock(o.end)),
            (false, _) => format!("{} → {} {}", clock(o.start), time::date(day_of(o.end)), clock(o.end)),
        }
    }

    fn agenda_row(&self, o: &Occurrence, picked: bool, wall: i64) -> Node {
        let event = &self.events[o.event];
        let proposed = event.status == Status::Tentative;
        let past = o.end.max(o.start + 1) <= wall;
        let on = o.start <= wall && wall < o.end;
        let time_tone = if on { Tone::Accent } else if past { Tone::Dim } else { Tone::Muted };
        let mut row = vec![
            Node::Text(Text { text: self.when(o), tone: Some(time_tone), small: true, width: Some(110), ..Text::default() }),
            Node::Text(Text { text: event.summary.clone(), tone: past.then_some(Tone::Dim), grow: true, ..Text::default() }),
        ];
        if proposed {
            row.push(text("proposed", Tone::Warning, true));
        }
        if !event.location.is_empty() {
            row.push(text(&event.location, Tone::Muted, true));
        }
        let mut children = vec![Node::Row { children: row, gap: 10, center: true }];
        if picked && self.open {
            if !event.description.trim().is_empty() {
                children.push(Node::Text(Text { text: event.description.trim().into(), small: true, grow: true, ..Text::default() }));
            }
            if event.rule.is_some() {
                children.push(text("Repeats", Tone::Dim, true));
            }
            if !event.from.is_empty() {
                children.push(text(&format!("From: {}", event.from), Tone::Dim, true));
            }
            if proposed {
                children.push(Node::Row { children: vec![button("Accept", "accept"), button("Decline", "decline")], gap: 8, center: true });
            }
        }
        Node::Frame(Frame {
            children,
            fill: Some(if picked { Fill::User } else if proposed { Fill::Pending } else { Fill::Background }),
            pad: (10, 5),
            gap: 4,
            round: Round::Small,
            press: Some(format!("pick:{}:{}", o.start, event.uid)),
            ..Frame::default()
        })
    }

    fn week_column(&self, day: i64, today: i64, shown: &[Occurrence], picked: Option<&Occurrence>, wall: i64) -> Node {
        let (_, _, date) = time::civil_from_days(day);
        let head = format!("{} {date}", time::WEEKDAYS[time::weekday(day)]);
        let mut children = vec![Node::Text(Text { text: head, bold: true, tone: Some(if day == today { Tone::Accent } else { Tone::Muted }), grow: true, ..Text::default() })];
        for o in shown.iter().filter(|o| day_of(o.start) == day || (o.start < day * DAY && o.end > day * DAY)) {
            let event = &self.events[o.event];
            let past = o.end.max(o.start + 1) <= wall;
            let when = if event.all_day { "all day".to_string() } else if day_of(o.start) == day { clock(o.start) } else { "cont.".into() };
            let fill = if picked == Some(o) { Fill::User } else if event.status == Status::Tentative { Fill::Pending } else { Fill::Surface };
            children.push(Node::Frame(Frame {
                children: vec![
                    text(&when, if past { Tone::Dim } else { Tone::Muted }, true),
                    Node::Text(Text { text: event.summary.clone(), small: true, tone: past.then_some(Tone::Dim), grow: true, ..Text::default() }),
                ],
                fill: Some(fill),
                pad: (6, 4),
                gap: 1,
                round: Round::Small,
                press: Some(format!("pick:{}:{}", o.start, event.uid)),
                ..Frame::default()
            }));
        }
        Node::Frame(Frame { children, pad: (4, 4), gap: 4, rule: Some(if day == today { Tone::Accent } else { Tone::Border }), ..Frame::default() })
    }
}

fn layout(bar: Node) -> Node {
    Node::Column(vec![Node::Blocks { empty: None }, bar])
}

fn text(said: &str, tone: Tone, small: bool) -> Node {
    Node::Text(Text { text: said.into(), tone: Some(tone), small, ..Text::default() })
}

fn button(label: &str, press: &str) -> Node {
    Node::Button { label: label.into(), press: press.into() }
}

fn framed(children: Vec<Node>) -> Node {
    Node::Frame(Frame { children, pad: (16, 10), gap: 6, ..Frame::default() })
}

#[cfg(test)]
mod tests;

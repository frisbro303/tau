//! The Planner: the user's days planned, today and the week ahead, by an agent of its own, the
//! planner, in the background. Each day's fixed events (meetings, appointments) and to-dos (mail
//! to answer, say), found in the user's mail and calendar (`guide`), as a file a day (`plan`).
//! Tau runs it from the start, out of sight: it plans each morning from six by itself, and looks
//! again every two hours through the day, on Sonnet. The user goes from day to day (‹ ›, ← →),
//! and through the to-dos (↑ ↓, j k), checking them off (space, ↵).
//! What they check off or add stays theirs. Any chat adds to the plan (`planner_add`) and tells the planner what the user says
//! (`planner_tell`): the session's told where it is (`Props`).

pub mod guide;
pub mod plan;

use std::collections::{BTreeMap, BTreeSet};

use plan::{Plan, minutes};
use serde_json::{Value, json};
use tau_protocol::{Action, Agent, Cmd, Color, Command, Entry, Flags, Grant, Heard, Key, Manifest, Message, Msg, Node, Presence, Setup, Tool, View, div, text};
use tau_sdk::{App, block};

const PLANNER: u32 = 1;
/// The zone the plans' times are in, till the user names another: never the computer's own.
const ZONE: &str = "Europe/Copenhagen";
const FOLDER: &str = "~/.tau/planner";
/// Where the plans were kept when the Planner was called Today: a day not yet moved is read there.
const BEFORE: &str = "~/.tau/today";
/// How often it looks at the time, and how long between the planner's looks through the day.
const TICK: u64 = 5 * 60 * 1000;
const EVERY: i64 = 2 * 3600;
/// The hours it plans in by itself: the morning's from the first, looks till the last.
const MORNING: i64 = 6;
const EVENING: i64 = 21;
/// How soon an event is a notice.
const SOON: i64 = 10;
const DAY: i64 = 86_400;
/// How many days it plans: today and those after.
const AHEAD: i64 = 7;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    Morning,
    Check,
    Asked,
}

#[derive(Default)]
pub struct Today {
    /// It's been given the user's models and tau's tools.
    able: bool,
    /// The time as last told (seconds, UTC), when (`now`), and the zone's minutes ahead of UTC.
    clock: Option<(i64, u64, i32)>,
    /// The zone the plans are in, by its IANA name, if the user named one; and the computer's
    /// own zone's minutes ahead of UTC, which what it reads from Mail and Calendar is in.
    zone: Option<String>,
    local: Option<i32>,
    /// Today, and the day shown, if it's another.
    day: Option<i64>,
    shown: Option<i64>,
    /// The days' plans read, and those being read.
    plans: BTreeMap<i64, Plan>,
    reading: BTreeSet<i64>,
    /// When the planner last ran: the day, and the time (UTC).
    ran: Option<(i64, i64)>,
    running: Option<Why>,
    /// A run asked for before the days it plans were read, or while it ran.
    wanted: Option<Why>,
    /// What the user tells the planner, for its next run.
    told: Vec<String>,
    said: String,
    failed: Option<String>,
    now: u64,
    /// What's been asked for from a chat, not yet in its day's plan.
    asked: Vec<Value>,
    moving: Vec<Value>,
    /// The to-do picked with the keyboard, by its id.
    picked: Option<String>,
}

impl App for Today {
    fn manifest() -> Manifest {
        let today = Entry {
            id: "planner".into(),
            name: "Planner".into(),
            about: "your day: meetings, and what to do from your mail".into(),
            keys: Some("cmd-d".into()),
            one: true,
            background: true,
            ..Entry::default()
        };
        let add = Tool {
            name: "add".into(),
            description: "Put something in the user's day plan, in tau's Planner session: a to-do (a reply to write, a call to make), or, \
                          with `kind: fixed` or an `end`, something at a set time (a meeting, an appointment). For when the user asks to \
                          add something to their day, their to-dos or their plan. Each day's plan is ~/.tau/planner/<YYYY-MM-DD>.json, to \
                          read when they ask what's on it, never to edit: move or take things off with `planner_move`."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short, as they'd write it: \"Reply to Anna about Friday\"" },
                    "kind": { "type": "string", "enum": ["todo", "fixed"], "description": "A to-do (the default), or at a set time" },
                    "date": { "type": "string", "description": "YYYY-MM-DD; today if not given" },
                    "start": { "type": "string", "description": "HH:MM in the plan's time zone (Europe/Copenhagen unless the user named another; never the computer's): when it starts, or when to do a to-do" },
                    "end": { "type": "string", "description": "HH:MM in the plan's time zone" },
                    "where": { "type": "string" },
                    "why": { "type": "string", "description": "A few words, for a to-do" },
                    "minutes": { "type": "integer", "description": "How long a to-do takes" }
                },
                "required": ["title"]
            }),
        };
        let tell = Tool {
            name: "tell".into(),
            description: "Tell the planner of the user's day, in tau's Planner session, what the user says for it: an answer to a question \
                          it asked, how they read their mail, or what they want in their plan or not. It plans the day again with it. \
                          With `zone`, the time zone the plan's times are in from now on, when the user says so (it's \
                          Europe/Copenhagen till then, whatever the computer's set to)."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "said": { "type": "string", "description": "What the user says, in their words" },
                    "zone": { "type": "string", "description": "An IANA time zone, \"Europe/Copenhagen\" say" }
                }
            }),
        };
        let shift = Tool {
            name: "move".into(),
            description: "Move a to-do or event in the user's day plan, in tau's Planner session, to another day, or take it off the plan. \
                          For when the user wants something done another day, or not at all. Use this, never edit the plan's files: \
                          the session keeps them and would write over the change."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Its title as in the plan, or its id" },
                    "from": { "type": "string", "description": "YYYY-MM-DD, the day it's on; today if not given" },
                    "to": { "type": "string", "description": "YYYY-MM-DD, the day to move it to; not given, it's taken off the plan" }
                },
                "required": ["title"]
            }),
        };
        Manifest { commands: vec![today], tools: vec![add, tell, shift], ..tau_sdk::manifest("planner") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let able = flags.grants.contains(&Grant::Models) && flags.grants.contains(&Grant::Tools) && flags.grants.contains(&Grant::Files);
        let saved: Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let ran = saved["ran"].as_array().and_then(|ran| Some((ran.first()?.as_i64()?, ran.get(1)?.as_i64()?)));
        let zone = saved["zone"].as_str().map(str::to_string);
        let mut today = Today { able, ran, zone, ..Today::default() };
        let mut out = vec![today.time(), Cmd::Wake { after: TICK, tag: "tick".into() }];
        today.given(&flags.props, &mut out);
        (today, out)
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "add" => return called(input, now),
            Msg::Call { tool, input } if tool == "move" => return moved(input, now),
            Msg::Call { tool, input } if tool == "tell" => {
                let said = input["said"].as_str().map(str::trim).filter(|said| !said.is_empty());
                let zone = input["zone"].as_str().map(str::trim).filter(|zone| !zone.is_empty());
                let answer = match (said, zone) {
                    (None, None) => return vec![Cmd::Answer(Err("give it what the user `said`, or a `zone`".into()))],
                    (Some(_), None) => "Told the planner: it plans again with it.".to_string(),
                    (None, Some(zone)) => format!("The plan's times are in {zone} from now on; if there's no such zone, the Planner says so."),
                    (Some(_), Some(zone)) => format!("Told the planner, and the plan's times are in {zone} from now on; if there's no such zone, the Planner says so."),
                };
                let props = json!({ "tell": said, "zone": zone, "asked": now });
                return vec![Cmd::Start { plugin: "planner".into(), props }, Cmd::Answer(Ok(answer))];
            }
            Msg::Props(props) => self.given(&props, &mut out),
            Msg::Time { zone, utc, offset, local } if zone == self.zone() => {
                let offset = offset.unwrap_or_else(|| {
                    self.failed = Some(format!("There's no time zone called {zone}: the times are the computer's till you name another."));
                    local
                });
                self.clock = Some((utc, now, offset));
                self.local = Some(local);
                self.turn_day(&mut out);
            }
            Msg::Woke(tag) if tag == "tick" => out.extend([self.time(), Cmd::Wake { after: TICK, tag: "tick".into() }]),
            Msg::Grants(grants) => self.able = [Grant::Models, Grant::Tools, Grant::Files].iter().all(|grant| grants.contains(grant)),
            Msg::Read { path, text } => {
                if text.is_err()
                    && let Some(day) = self.reading.iter().copied().find(|day| path == file(*day))
                {
                    out.push(Cmd::Read(before(day)));
                } else if let Some(day) = self.reading.iter().copied().find(|day| path == file(*day) || path == before(*day)) {
                    self.reading.remove(&day);
                    let plan = text.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Plan { date: iso(day), ..Plan::default() });
                    self.plans.insert(day, plan);
                }
            }
            Msg::Wrote { done: Err(why), .. } => self.failed = Some(format!("Couldn't save the plan: {why}")),
            Msg::Agent(PLANNER, heard) => self.heard(heard, &mut out),
            Msg::Pressed(what) | Msg::Owner(Message::Do(what)) => self.pressed(&what, &mut out),
            Msg::Key { field: None, key } => match key {
                Key::Left | Key::Char('h') => self.pressed("earlier", &mut out),
                Key::Right | Key::Char('l') => self.pressed("later", &mut out),
                Key::Char('t') => self.pressed("today", &mut out),
                Key::Down | Key::Char('j') => self.pick(1),
                Key::Up | Key::Char('k') => self.pick(-1),
                Key::FastDown | Key::Char('G') => self.pick(isize::MAX),
                Key::FastUp | Key::Char('g') => self.pick(isize::MIN),
                Key::Escape => self.picked = None,
                Key::Enter | Key::Char(' ') | Key::Char('x') => {
                    if let Some(id) = self.picked.clone() {
                        self.pressed(&format!("toggle:{id}"), &mut out);
                    }
                }
                _ => {}
            },
            _ => {}
        }
        self.settle(&mut out);
        if let Some(why) = self.wanted.filter(|_| self.running.is_none() && self.ready()) {
            self.wanted = None;
            self.run(why, &mut out);
        }
        self.consider(&mut out);
        out
    }

    fn view(&self) -> View {
        let agents = if self.able { vec![Agent { id: PLANNER, setup: Setup { instructions: guide::INSTRUCTIONS.into(), tools: None, approve: false } }] } else { vec![] };
        let blocks = vec![block(0, self.head(), false), block(1, self.fixed(), false), block(2, self.todos(), false)];
        let ui = div().grow().child(Node::Blocks { empty: None });
        View { title: "Planner".into(), ui: Some(ui.into()), blocks, presence: Some(self.presence()), agents, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        Some(json!({ "ran": self.ran.map(|(day, at)| vec![day, at]), "zone": self.zone }).to_string())
    }
}

/// Where day `day`'s plan is kept.
fn file(day: i64) -> String {
    format!("{FOLDER}/{}.json", iso(day))
}

fn before(day: i64) -> String {
    format!("{BEFORE}/{}.json", iso(day))
}

/// A model asked for something in the plan: it's given to the session, where it is.
fn called(input: Value, now: u64) -> Vec<Cmd> {
    let title = input["title"].as_str().map(str::trim).unwrap_or_default().to_string();
    if title.is_empty() {
        return vec![Cmd::Answer(Err("give it a `title`".into()))];
    }
    let time = |name: &str| input[name].as_str().is_none_or(|at| minutes(at).is_some_and(|at| (0..24 * 60).contains(&at)));
    if !time("start") || !time("end") {
        return vec![Cmd::Answer(Err("times are HH:MM".into()))];
    }
    if let Some(date) = input["date"].as_str()
        && !dated(date)
    {
        return vec![Cmd::Answer(Err("the date is YYYY-MM-DD".into()))];
    }
    let fixed = input["kind"] == "fixed" || input["end"].is_string();
    let when = input["date"].as_str().map_or("today".to_string(), |date| format!("on {date}"));
    let said = format!("Put {} \"{title}\" in the plan {when}.", if fixed { "the event" } else { "the to-do" });
    vec![Cmd::Start { plugin: "planner".into(), props: json!({ "add": input, "asked": now }) }, Cmd::Answer(Ok(said))]
}

fn dated(date: &str) -> bool {
    date.len() == 10 && date.bytes().enumerate().all(|(at, b)| if at == 4 || at == 7 { b == b'-' } else { b.is_ascii_digit() })
}

fn moved(input: Value, now: u64) -> Vec<Cmd> {
    let title = input["title"].as_str().map(str::trim).unwrap_or_default();
    if title.is_empty() {
        return vec![Cmd::Answer(Err("give it the `title` it has in the plan".into()))];
    }
    if ["from", "to"].iter().any(|name| input[*name].as_str().is_some_and(|date| !dated(date))) {
        return vec![Cmd::Answer(Err("dates are YYYY-MM-DD".into()))];
    }
    let from = input["from"].as_str().map_or("today".to_string(), |date| format!("on {date}"));
    let said = match input["to"].as_str() {
        Some(to) => format!("Moving \"{title}\" {from} to {to}; if it isn't found there, the Planner says so."),
        None => format!("Taking \"{title}\" {from} off the plan; if it isn't found there, the Planner says so."),
    };
    vec![Cmd::Start { plugin: "planner".into(), props: json!({ "move": input, "asked": now }) }, Cmd::Answer(Ok(said))]
}

impl Today {
    /// The zone the plans' times are in.
    fn zone(&self) -> &str {
        self.zone.as_deref().unwrap_or(ZONE)
    }

    fn time(&self) -> Cmd {
        Cmd::Time { zone: self.zone().to_string() }
    }

    /// The time in the plan's zone now, in seconds since 1970.
    fn wall(&self) -> Option<i64> {
        let (utc, at, offset) = self.clock?;
        Some(utc + (self.now.saturating_sub(at) / 1000) as i64 + offset as i64 * 60)
    }

    fn utc(&self) -> Option<i64> {
        let (_, _, offset) = self.clock?;
        Some(self.wall()? - offset as i64 * 60)
    }

    /// The day shown: today, unless the user's gone to another.
    fn showing(&self) -> Option<i64> {
        self.shown.or(self.day)
    }

    /// Day `day`'s plan, read if it isn't.
    fn load(&mut self, day: i64, out: &mut Vec<Cmd>) {
        if !self.plans.contains_key(&day) && self.reading.insert(day) {
            out.push(Cmd::Read(file(day)));
        }
    }

    /// The days the planner plans: today and those ahead.
    fn window(&self) -> std::ops::Range<i64> {
        let today = self.day.unwrap_or_default();
        today..today + AHEAD
    }

    fn ready(&self) -> bool {
        self.day.is_some() && self.window().all(|day| self.plans.contains_key(&day))
    }

    /// A new day: its plan, and those ahead, read.
    fn turn_day(&mut self, out: &mut Vec<Cmd>) {
        let Some(day) = self.wall().map(|wall| wall.div_euclid(DAY)) else { return };
        if self.day != Some(day) {
            self.day = Some(day);
            self.plans.retain(|had, _| (day - 7..day + AHEAD).contains(had) || Some(*had) == self.shown);
            for day in self.window() {
                self.load(day, out);
            }
        }
    }

    /// What a chat asked of it: something put in the plan, or said to the planner.
    fn given(&mut self, props: &Value, out: &mut Vec<Cmd>) {
        self.asked.extend(props.get("add").cloned());
        self.moving.extend(props.get("move").cloned());
        if let Some(zone) = props["zone"].as_str().filter(|zone| *zone != self.zone()) {
            self.zone = Some(zone.to_string());
            self.failed = None;
            out.extend([self.time(), Cmd::Save]);
        }
        if let Some(said) = props["tell"].as_str() {
            self.told.push(said.to_string());
            self.ask(Why::Asked, out);
        }
    }

    /// What's been asked for from a chat, put in its day's plan, once that's read.
    fn settle(&mut self, out: &mut Vec<Cmd>) {
        let Some(today) = self.day else { return };
        for asked in std::mem::take(&mut self.asked) {
            let day = asked["date"].as_str().and_then(day_of).unwrap_or(today);
            match self.plans.get_mut(&day) {
                Some(plan) => {
                    plan.take(&asked);
                    self.write(day, out);
                }
                None => {
                    self.load(day, out);
                    self.asked.push(asked);
                }
            }
        }
        for asked in std::mem::take(&mut self.moving) {
            let from = asked["from"].as_str().and_then(day_of).unwrap_or(today);
            let to = asked["to"].as_str().and_then(day_of);
            let missing: Vec<i64> = [Some(from), to].into_iter().flatten().filter(|day| !self.plans.contains_key(day)).collect();
            if !missing.is_empty() {
                for day in missing {
                    self.load(day, out);
                }
                self.moving.push(asked);
                continue;
            }
            let title = asked["title"].as_str().unwrap_or_default();
            let Some(item) = self.plans.get_mut(&from).and_then(|plan| plan.pull(title)) else {
                self.failed = Some(format!("Couldn't find \"{title}\" on {} to move it.", iso(from)));
                continue;
            };
            self.told.push(match to {
                Some(to) => format!("I moved \"{}\" from {} to {}.", item.title(), iso(from), iso(to)),
                None => format!("I took \"{}\" off {}'s plan.", item.title(), iso(from)),
            });
            if let Some(to) = to {
                if let Some(plan) = self.plans.get_mut(&to) {
                    plan.put(item);
                }
                self.write(to, out);
            }
            if to != Some(from) {
                self.write(from, out);
            }
        }
    }

    /// Whether it's time for the planner: the morning's plan, or a look later in the day.
    fn consider(&mut self, out: &mut Vec<Cmd>) {
        let (Some(wall), Some(utc), Some(today)) = (self.wall(), self.utc(), self.day) else { return };
        if !self.able || self.running.is_some() || self.wanted.is_some() {
            return;
        }
        let hour = wall.rem_euclid(DAY) / 3600;
        match self.ran {
            Some((day, _)) if day != today && hour >= MORNING => self.ask(Why::Morning, out),
            None if hour >= MORNING => self.ask(Why::Morning, out),
            Some((_, at)) if utc - at >= EVERY && (MORNING + 1..EVENING).contains(&hour) => self.ask(Why::Check, out),
            _ => {}
        }
    }

    /// The planner asked to run, now or once the days it plans are read.
    fn ask(&mut self, why: Why, out: &mut Vec<Cmd>) {
        if !self.able {
            self.failed = Some("The Planner needs your models, tau's tools and your files.".into());
        } else if self.running.is_some() || !self.ready() {
            self.wanted = Some(why);
            for day in self.window() {
                self.load(day, out);
            }
        } else {
            self.run(why, out);
        }
    }

    fn run(&mut self, why: Why, out: &mut Vec<Cmd>) {
        let (Some(wall), Some(utc), Some((_, _, offset)), Some(today)) = (self.wall(), self.utc(), self.clock, self.day) else { return };
        let why = if why == Why::Check && self.ran.is_none_or(|(day, _)| day != today) { Why::Morning } else { why };
        let kind = match why {
            Why::Morning => "morning",
            Why::Check => "check",
            Why::Asked => "asked",
        };
        let mut zone = format!("{} ({})", self.zone(), utc_offset(offset));
        if let Some(local) = self.local.filter(|local| *local != offset) {
            zone.push_str(&format!(
                ". Every time in the plans is in that zone. The computer's clock is set to another, {}: times you read through it (Calendar, Mail, `date`) are in that one, so convert them",
                utc_offset(local)
            ));
        }
        let plans: Vec<&Plan> = self.window().filter_map(|day| self.plans.get(&day)).collect();
        let mut prompt = format!(
            "Run: {kind}. Now: {} {} {}, {zone}.\nYesterday's plan: {}\nThe plans for today and the {} days after, as they are:\n```json\n{}\n```\n",
            WEEKDAYS[weekday(today)],
            iso(today),
            clock(wall),
            file(today - 1),
            AHEAD - 1,
            serde_json::to_string_pretty(&plans).unwrap_or_default()
        );
        if !self.told.is_empty() {
            prompt.push_str(&format!("The user says:\n{}\n", self.told.drain(..).collect::<Vec<_>>().join("\n")));
        }
        (self.running, self.ran) = (Some(why), Some((today, utc)));
        (self.said, self.failed) = (String::new(), None);
        out.extend([Cmd::Save, Cmd::Agent(PLANNER, Command::Clear), Cmd::Agent(PLANNER, Command::Run(prompt))]);
    }

    fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) {
        match heard {
            Heard::Models { models, current } => {
                let provider = current.split('/').next().unwrap_or_default();
                let sonnet = |m: &&tau_protocol::Model| m.id.contains("sonnet") || m.name.to_lowercase().contains("sonnet");
                let model = models.iter().filter(sonnet).find(|m| m.provider == provider).or_else(|| models.iter().find(sonnet));
                if let Some(model) = model.map(tau_protocol::Model::full).filter(|model| *model != current) {
                    out.push(Cmd::Agent(PLANNER, Command::SetModel(model)));
                }
            }
            Heard::Text(said) if self.running.is_some() => self.said.push_str(&said),
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } if self.running.take().is_some() => {
                match plan::answer(&self.said) {
                    Some(answer) => self.planned(answer, out),
                    None if self.failed.is_some() => {}
                    None => self.failed = Some("The planner answered without a plan.".into()),
                }
            }
            _ => {}
        }
    }

    /// What the planner answered: each day it planned, merged into its plan and written.
    fn planned(&mut self, mut answer: plan::Answer, out: &mut Vec<Cmd>) {
        let (Some(today), Some(utc)) = (self.day, self.utc()) else { return };
        let mut changed = BTreeSet::from([today]);
        for planned in answer.days(&iso(today)) {
            let Some(day) = day_of(&planned.date).filter(|day| self.window().contains(day)) else { continue };
            if let Some(plan) = self.plans.get_mut(&day) {
                plan.merge(planned, utc);
                changed.insert(day);
            }
        }
        if let Some(plan) = self.plans.get_mut(&today) {
            (plan.summary, plan.question, plan.checked) = (answer.summary, answer.question.filter(|q| !q.trim().is_empty()), Some(utc));
        }
        for day in changed {
            self.write(day, out);
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        let Some(shown) = self.showing() else { return };
        if let Some(id) = what.strip_prefix("toggle:") {
            if let Some(plan) = self.plans.get_mut(&shown) {
                plan.toggle(id);
            }
            return self.write(shown, out);
        }
        let go = match what {
            "earlier" => Some(shown - 1),
            "later" => Some(shown + 1),
            "today" => self.day,
            _ => None,
        };
        if let Some(day) = go {
            self.shown = Some(day).filter(|day| Some(*day) != self.day);
            self.picked = None;
            return self.load(day, out);
        }
        match what {
            "plan" => self.ask(Why::Asked, out),
            "clear-done" => {
                if let Some(plan) = self.plans.get_mut(&shown) {
                    plan.todos.retain(|todo| !todo.done);
                }
                self.write(shown, out);
            }
            _ => {}
        }
    }

    /// The keyboard's pick moved `by` to-dos, held at the ends; from none, down picks the first
    /// and up the last.
    fn pick(&mut self, by: isize) {
        let Some(plan) = self.showing().and_then(|shown| self.plans.get(&shown)) else { return };
        let last = plan.todos.len() as isize - 1;
        if last < 0 {
            self.picked = None;
            return;
        }
        let at = match self.picked.as_ref().and_then(|id| plan.todos.iter().position(|todo| &todo.id == id)) {
            Some(at) => (at as isize).saturating_add(by).clamp(0, last),
            None if by > 0 => 0,
            None => last,
        };
        self.picked = Some(plan.todos[at as usize].id.clone());
    }

    fn write(&self, day: i64, out: &mut Vec<Cmd>) {
        if let Some(plan) = self.plans.get(&day) {
            out.push(Cmd::Write { path: file(day), text: serde_json::to_string_pretty(plan).unwrap_or_default() });
        }
    }

    /// Minutes into the day, now.
    fn minute(&self) -> i64 {
        self.wall().map_or(0, |wall| wall.rem_euclid(DAY) / 60)
    }

    fn head(&self) -> Node {
        let mut head = div().pad(16, 10).gap(6);
        let (Some(today), Some(shown)) = (self.day, self.showing()) else { return head.child(text("Planner").bold().size(18)).into() };
        let (_, month, date) = civil(shown);
        let title = format!("{} {date} {}", WEEKDAY_NAMES[weekday(shown)], MONTHS[month as usize - 1]);
        let near = match shown - today {
            0 => "Today",
            1 => "Tomorrow",
            -1 => "Yesterday",
            _ => "",
        };
        let arrow = |said: &str, press: &str| div().pad(8, 0).round(4).hover(Color::Surface).press(press).child(text(said).size(18).color(Color::Muted));
        let mut line = div().row().gap(8).center().child(arrow("‹", "earlier")).child(text(title).bold().size(18)).child(arrow("›", "later"));
        if shown != today {
            line = line.child(text(near).color(Color::Muted).grow());
            line = line.child(div().pad(10, 3).round(4).border(Color::Border).hover(Color::Surface).press("today").child(text("Back to today")));
        } else {
            line = line.child(text(near).color(Color::Accent));
        }
        head = head.child(line);
        if let Some(failed) = &self.failed {
            head = head.child(text(failed.clone()).color(Color::Danger));
        }
        if shown != today {
            return head.into();
        }
        let plan = self.plans.get(&today);
        if let Some(plan) = plan.filter(|plan| !plan.summary.is_empty()) {
            head = head.child(text(plan.summary.clone()).color(Color::Muted));
        }
        let offset = self.clock.map_or(0, |(_, _, offset)| offset as i64 * 60);
        let mut when = div().row().gap(6).center().size(12);
        if self.running.is_some() {
            when = when.child(text("●").color(Color::Accent));
        }
        if let Some(at) = plan.and_then(|plan| plan.checked) {
            when = when.child(text(format!("Planned at {}, next look around {}", clock(at + offset), clock(at + offset + EVERY))).color(Color::Dim));
        }
        when = when.child(text(format!("Times in {}", self.zone())).color(Color::Dim));
        head = head.child(when);
        if let Some(question) = plan.and_then(|plan| plan.question.as_ref()) {
            head = head.child(text(format!("The planner asks: {question} (answer in any chat)")).color(Color::Warning));
        }
        head.into()
    }

    fn fixed(&self) -> Node {
        let mut section = div().pad(16, 6).gap(2).child(text("At set times").bold().color(Color::Muted));
        let (Some(today), Some(shown)) = (self.day, self.showing()) else { return section.into() };
        let fixed = self.plans.get(&shown).map(|plan| plan.fixed.as_slice()).unwrap_or_default();
        if fixed.is_empty() {
            return section.child(text("Nothing at a set time.").color(Color::Dim)).into();
        }
        let now = match shown.cmp(&today) {
            std::cmp::Ordering::Less => 24 * 60,
            std::cmp::Ordering::Equal => self.minute(),
            std::cmp::Ordering::Greater => -1,
        };
        for event in fixed {
            let (start, end) = (event.start.as_deref().and_then(minutes), event.end.as_deref().and_then(minutes));
            let past = end.or(start).is_some_and(|end| end <= now);
            let on = start.is_some_and(|start| start <= now) && end.is_some_and(|end| now < end);
            let when = match (&event.start, &event.end) {
                (Some(start), Some(end)) => format!("{start}–{end}"),
                (Some(start), None) => start.clone(),
                _ => "all day".into(),
            };
            let row = div()
                .row()
                .gap(10)
                .center()
                .pad(10, 4)
                .round(4)
                .fill(on.then_some(Color::User))
                .child(text(when).width(110).color(if on { Color::Accent } else if past { Color::Dim } else { Color::Muted }))
                .child(text(event.title.clone()).grow().color(if past { Color::Dim } else { Color::Foreground }))
                .child(text(event.place.clone()).color(Color::Dim));
            section = section.child(row);
        }
        section.into()
    }

    fn todos(&self) -> Node {
        let Some(plan) = self.showing().and_then(|shown| self.plans.get(&shown)) else { return div().into() };
        let left = plan.left();
        let heading = if plan.todos.is_empty() { "To do".to_string() } else { format!("To do · {left} left") };
        let mut section = div().pad(16, 6).gap(2).child(text(heading).bold().color(Color::Muted));
        if plan.todos.is_empty() {
            return section.child(text("Nothing to do.").color(Color::Dim)).into();
        }
        for todo in &plan.todos {
            let about: Vec<&str> = [todo.why.as_str(), todo.from.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
            let mut what = div().grow().gap(1).child(text(todo.title.clone()).color(if todo.done { Color::Dim } else { Color::Foreground }));
            if !about.is_empty() && !todo.done {
                what = what.child(text(about.join(" · ")).size(12).color(Color::Dim));
            }
            let when: Vec<String> = todo.at.iter().cloned().chain(todo.minutes.map(|minutes| format!("{minutes} min"))).collect();
            let picked = self.picked.as_ref() == Some(&todo.id);
            let row = div()
                .row()
                .gap(10)
                .center()
                .pad(10, 4)
                .round(4)
                .fill(picked.then_some(Color::Surface))
                .hover(Color::Surface)
                .press(format!("toggle:{}", todo.id))
                .child(text(if todo.done { "✓" } else { "○" }).width(16).color(if picked { Color::Accent } else if todo.done { Color::Success } else { Color::Muted }))
                .child(what)
                .child(text(when.join(" · ")).color(Color::Dim));
            section = section.child(row);
        }
        section.into()
    }

    /// For the status bar: what's on or next today, and a notice when something's about to
    /// start or the planner asks something.
    fn presence(&self) -> Presence {
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let mut actions = vec![action("later", "Next day"), action("earlier", "Day before")];
        if self.shown.is_some() {
            actions.push(action("today", "Back to today"));
        }
        actions.push(action("plan", "Plan again"));
        if self.showing().and_then(|shown| self.plans.get(&shown)).is_some_and(|plan| plan.todos.iter().any(|todo| todo.done)) {
            actions.push(action("clear-done", "Remove the done to-dos"));
        }
        let Some(plan) = self.day.and_then(|today| self.plans.get(&today)) else { return Presence { actions, ..Presence::default() } };
        let now = self.minute();
        let timed = plan.fixed.iter().filter_map(|event| Some((event, event.start.as_deref().and_then(minutes)?)));
        let on = timed.clone().find(|(event, start)| *start <= now && event.end.as_deref().and_then(minutes).is_some_and(|end| now < end));
        let next = timed.filter(|(_, start)| *start > now).min_by_key(|(_, start)| *start);
        let left = plan.left();
        let (status, color) = match (on, next) {
            (_, Some((event, start))) if start - now <= SOON => (format!("{} in {} min", event.title, start - now), Color::Accent),
            (Some((event, _)), _) => (format!("Now: {}, till {}", event.title, event.end.clone().unwrap_or_default()), Color::Accent),
            (None, Some((event, _))) => (format!("{} at {}", event.title, event.start.clone().unwrap_or_default()), Color::Muted),
            (None, None) if left > 0 => (format!("{left} to do"), Color::Muted),
            (None, None) => ("nothing left today".into(), Color::Dim),
        };
        let notice = match next {
            Some((event, start)) if start - now <= SOON => Some(format!("{} in {} min", event.title, start - now)),
            _ => plan.question.as_ref().map(|question| format!("asks: {question}")),
        };
        Presence { actions, status: Some(text(status).color(color).into()), notice }
    }
}

/// `YYYY-MM-DD` as days since 1970.
fn day_of(date: &str) -> Option<i64> {
    let mut parts = date.trim().splitn(3, '-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    Some(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468)
}

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const WEEKDAY_NAMES: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// The year, month and day of `days` since 1970.
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, month, day)
}

fn weekday(days: i64) -> usize {
    (days + 3).rem_euclid(7) as usize
}

fn iso(days: i64) -> String {
    let (year, month, day) = civil(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn utc_offset(minutes: i32) -> String {
    format!("UTC{}{:02}:{:02}", if minutes < 0 { '-' } else { '+' }, minutes.abs() / 60, minutes.abs() % 60)
}

fn clock(at: i64) -> String {
    let seconds = at.rem_euclid(DAY);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

tau_sdk::app!(Today);

#[cfg(test)]
mod tests;

//! Today: the day's plan, kept by an agent of its own, the planner, in the background. Its fixed
//! events (meetings, appointments) and its to-dos (mail to answer, say), found in the user's
//! mail and calendar (`guide`), as a file a day (`plan`). Tau runs it from the start, out of
//! sight: once the user's had it plan a day, it plans each morning from six by itself, and looks
//! again every two hours through the day, on Sonnet. What the user checks off or adds stays
//! theirs: here, or from any chat, with its tool (`today_add`), which the session's told
//! where it is (`Props`).

pub mod guide;
pub mod plan;

use plan::{Plan, minutes};
use serde_json::json;
use serde_json::Value;
use tau_protocol::{Action, Agent, Cmd, Color, Command, Entry, Flags, Grant, Heard, Manifest, Message, Msg, Node, Presence, Setup, Tool, View, When, div, text};
use tau_sdk::{App, block};

const PLANNER: u32 = 1;
const ADD: &str = "add";
const FOLDER: &str = "~/.tau/today";
/// How often it looks at the time, and how long between the planner's looks through the day.
const TICK: u64 = 5 * 60 * 1000;
const EVERY: i64 = 2 * 3600;
/// The hours it plans in by itself: the morning's from the first, looks till the last.
const MORNING: i64 = 6;
const EVENING: i64 = 21;
/// How soon an event is a notice.
const SOON: i64 = 10;
const DAY: i64 = 86_400;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    Morning,
    Check,
    Asked,
}

#[derive(Default)]
pub struct Today {
    /// The user's had it plan once: it plans by itself from then on.
    set_up: bool,
    /// It's been given the user's models and tau's tools.
    able: bool,
    /// The time as last told (seconds, UTC), when (`now`), and the zone's minutes ahead of UTC.
    clock: Option<(i64, u64, i32)>,
    day: Option<i64>,
    plan: Option<Plan>,
    running: Option<Why>,
    /// A run asked for before the day's plan was read.
    wanted: Option<Why>,
    /// What the user tells the planner, for its next run.
    told: Vec<String>,
    said: String,
    doing: Option<String>,
    failed: Option<String>,
    now: u64,
    /// What's been asked for from a chat, not yet in its day's plan; and of other days, being read.
    asked: Vec<Value>,
    elsewhere: Vec<(String, Vec<Value>)>,
}

impl App for Today {
    fn manifest() -> Manifest {
        let today = Entry {
            id: "today".into(),
            name: "Today".into(),
            about: "your day: meetings, and what to do from your mail".into(),
            one: true,
            background: true,
            ..Entry::default()
        };
        let add = Tool {
            name: "add".into(),
            description: "Put something in the user's day plan, in tau's Today session: a to-do (a reply to write, a call to make), or,                           with `kind: fixed` or an `end`, something at a set time (a meeting, an appointment). For when the user asks to                           add something to their day, their to-dos or their plan. Each day's plan is ~/.tau/today/<YYYY-MM-DD>.json, to                           read when they ask what's on it."
                .into(),
            input: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short, as they'd write it: \"Reply to Anna about Friday\"" },
                    "kind": { "type": "string", "enum": ["todo", "fixed"], "description": "A to-do (the default), or at a set time" },
                    "date": { "type": "string", "description": "YYYY-MM-DD; today if not given" },
                    "start": { "type": "string", "description": "HH:MM, local: when it starts, or when to do a to-do" },
                    "end": { "type": "string", "description": "HH:MM, local" },
                    "where": { "type": "string" },
                    "why": { "type": "string", "description": "A few words, for a to-do" },
                    "minutes": { "type": "integer", "description": "How long a to-do takes" }
                },
                "required": ["title"]
            }),
        };
        Manifest { commands: vec![today], tools: vec![add], ..tau_sdk::manifest("today") }
    }

    fn init(flags: Flags) -> (Self, Vec<Cmd>) {
        let saved: serde_json::Value = flags.saved.and_then(|saved| serde_json::from_str(&saved).ok()).unwrap_or_default();
        let able = flags.grants.contains(&Grant::Models) && flags.grants.contains(&Grant::Tools) && flags.grants.contains(&Grant::Files);
        let asked = flags.props.get("add").cloned().into_iter().collect();
        let today = Today { set_up: saved["set_up"].as_bool().unwrap_or(false), able, asked, ..Today::default() };
        (today, vec![Cmd::Clock, Cmd::Wake { after: TICK, tag: "tick".into() }])
    }

    fn update(&mut self, msg: Msg, now: u64) -> Vec<Cmd> {
        self.now = now;
        let mut out = vec![];
        match msg {
            Msg::Call { tool, input } if tool == "add" => return called(input, now),
            Msg::Props(props) => self.asked.extend(props.get("add").cloned()),
            Msg::Read { path, text } if self.elsewhere.iter().any(|(date, _)| path == dated(date)) => {
                let Some(at) = self.elsewhere.iter().position(|(date, _)| path == dated(date)) else { return out };
                let (date, asked) = self.elsewhere.remove(at);
                let mut plan: Plan = text.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Plan { date: date.clone(), ..Plan::default() });
                for asked in &asked {
                    plan.take(asked);
                }
                out.push(Cmd::Write { path, text: serde_json::to_string_pretty(&plan).unwrap_or_default() });
            }
            Msg::Clock { utc, offset } => {
                self.clock = Some((utc, now, offset));
                self.turn_day(&mut out);
            }
            Msg::Woke(tag) if tag == "tick" => out.extend([Cmd::Clock, Cmd::Wake { after: TICK, tag: "tick".into() }]),
            Msg::Grants(grants) => self.able = [Grant::Models, Grant::Tools, Grant::Files].iter().all(|grant| grants.contains(grant)),
            Msg::Read { path, text } if self.day.is_some_and(|day| path == file(day)) && self.plan.is_none() => {
                let date = self.day.map(iso).unwrap_or_default();
                self.plan = Some(text.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Plan { date, ..Plan::default() }));
                if let Some(why) = self.wanted.take() {
                    self.run(why, &mut out);
                }
            }
            Msg::Wrote { done: Err(why), .. } => self.failed = Some(format!("Couldn't save the plan: {why}")),
            Msg::Agent(PLANNER, heard) => self.heard(heard, &mut out),
            Msg::Pressed(what) | Msg::Owner(Message::Do(what)) => self.pressed(&what, &mut out),
            Msg::Entered { field, text, when } if field == ADD && !text.trim().is_empty() => {
                out.push(Cmd::SetField { id: ADD.into(), text: String::new() });
                match when {
                    When::Next => {
                        if let Some(plan) = &mut self.plan {
                            plan.add(&text);
                        }
                        self.write(&mut out);
                    }
                    _ => {
                        self.told.push(text.trim().to_string());
                        self.ask(Why::Asked, &mut out);
                    }
                }
            }
            _ => {}
        }
        self.settle(&mut out);
        self.consider(&mut out);
        out
    }

    fn view(&self) -> View {
        let agents = if self.able { vec![Agent { id: PLANNER, setup: Setup { instructions: guide::INSTRUCTIONS.into(), tools: None, approve: false } }] } else { vec![] };
        let blocks = vec![block(0, self.head(), false), block(1, self.fixed(), false), block(2, self.todos(), false)];
        let field = Node::Field { id: ADD.into(), placeholder: "Add a to-do (↵), or tell the planner something (⌘↵)…".into() };
        let bar = div().row().gap(12).center().pad(16, 6).fill(Color::Surface).child(field).child(button("Plan again", "plan"));
        let ui = div().grow().child(Node::Blocks { empty: None }).child(bar);
        View { title: "Today".into(), ui: Some(ui.into()), blocks, presence: Some(self.presence()), agents, ..View::default() }
    }

    fn save(&self) -> Option<String> {
        Some(json!({ "set_up": self.set_up }).to_string())
    }
}

/// Where day `day`'s plan is kept.
fn file(day: i64) -> String {
    dated(&iso(day))
}

fn dated(date: &str) -> String {
    format!("{FOLDER}/{date}.json")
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
        && !(date.len() == 10 && date.bytes().enumerate().all(|(at, b)| if at == 4 || at == 7 { b == b'-' } else { b.is_ascii_digit() }))
    {
        return vec![Cmd::Answer(Err("the date is YYYY-MM-DD".into()))];
    }
    let fixed = input["kind"] == "fixed" || input["end"].is_string();
    let when = input["date"].as_str().map_or("today".to_string(), |date| format!("on {date}"));
    let said = format!("Put {} \"{title}\" in the plan {when}.", if fixed { "the event" } else { "the to-do" });
    vec![Cmd::Start { plugin: "today".into(), props: json!({ "add": input, "asked": now }) }, Cmd::Answer(Ok(said))]
}

impl Today {
    /// Local time now, in seconds since 1970.
    fn wall(&self) -> Option<i64> {
        let (utc, at, offset) = self.clock?;
        Some(utc + (self.now.saturating_sub(at) / 1000) as i64 + offset as i64 * 60)
    }

    fn utc(&self) -> Option<i64> {
        let (_, _, offset) = self.clock?;
        Some(self.wall()? - offset as i64 * 60)
    }

    /// A new day: its plan read.
    fn turn_day(&mut self, out: &mut Vec<Cmd>) {
        let Some(day) = self.wall().map(|wall| wall.div_euclid(DAY)) else { return };
        if self.day != Some(day) {
            (self.day, self.plan) = (Some(day), None);
            out.push(Cmd::Read(file(day)));
        }
    }

    /// What's been asked for from a chat, put in its day's plan: today's once it's read, another
    /// day's read for it.
    fn settle(&mut self, out: &mut Vec<Cmd>) {
        let Some(day) = self.day else { return };
        let today = iso(day);
        let mut wrote = false;
        for asked in std::mem::take(&mut self.asked) {
            let date = asked["date"].as_str().unwrap_or(&today).to_string();
            if date != today {
                match self.elsewhere.iter_mut().find(|(had, _)| *had == date) {
                    Some((_, waiting)) => waiting.push(asked),
                    None => {
                        out.push(Cmd::Read(dated(&date)));
                        self.elsewhere.push((date, vec![asked]));
                    }
                }
                continue;
            }
            match &mut self.plan {
                Some(plan) => {
                    plan.take(&asked);
                    wrote = true;
                }
                None => self.asked.push(asked),
            }
        }
        if wrote {
            self.write(out);
        }
    }

    /// Whether it's time for the planner: the morning's plan, or a look later in the day.
    fn consider(&mut self, out: &mut Vec<Cmd>) {
        let (Some(wall), Some(utc), Some(plan)) = (self.wall(), self.utc(), &self.plan) else { return };
        if !self.set_up || !self.able || self.running.is_some() {
            return;
        }
        let hour = wall.rem_euclid(DAY) / 3600;
        match plan.checked {
            None if hour >= MORNING => self.run(Why::Morning, out),
            Some(checked) if utc - checked >= EVERY && (MORNING + 1..EVENING).contains(&hour) => self.run(Why::Check, out),
            _ => {}
        }
    }

    /// The planner asked to run now, or once the day's plan is read.
    fn ask(&mut self, why: Why, out: &mut Vec<Cmd>) {
        if !self.set_up {
            self.set_up = true;
            out.push(Cmd::Save);
        }
        if !self.able {
            self.failed = Some("Today needs your models, tau's tools and your files.".into());
        } else if self.running.is_some() {
            self.wanted = Some(why);
        } else if self.plan.is_some() {
            self.run(why, out);
        } else {
            self.wanted = Some(why);
        }
    }

    fn run(&mut self, why: Why, out: &mut Vec<Cmd>) {
        let (Some(wall), Some((_, _, offset)), Some(plan)) = (self.wall(), self.clock, &self.plan) else { return };
        let why = if plan.checked.is_none() && why == Why::Check { Why::Morning } else { why };
        let day = wall.div_euclid(DAY);
        let kind = match why {
            Why::Morning => "morning",
            Why::Check => "check",
            Why::Asked => "asked",
        };
        let zone = format!("UTC{}{:02}:{:02}", if offset < 0 { '-' } else { '+' }, offset.abs() / 60, offset.abs() % 60);
        let mut prompt = format!(
            "Run: {kind}. Now: {} {} {}, {zone}.\nYesterday's plan: {}\nThe plan as it is:\n```json\n{}\n```\n",
            WEEKDAYS[weekday(day)],
            iso(day),
            clock(wall),
            file(day - 1),
            serde_json::to_string_pretty(plan).unwrap_or_default()
        );
        if !self.told.is_empty() {
            prompt.push_str(&format!("The user says:\n{}\n", self.told.drain(..).collect::<Vec<_>>().join("\n")));
        }
        self.running = Some(why);
        (self.said, self.doing, self.failed) = (String::new(), None, None);
        out.extend([Cmd::Agent(PLANNER, Command::Clear), Cmd::Agent(PLANNER, Command::Run(prompt))]);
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
            Heard::ToolCall { summary, .. } => self.doing = Some(summary),
            Heard::Error(why) => self.failed = Some(why),
            Heard::Done { .. } if self.running.take().is_some() => {
                self.doing = None;
                let utc = self.utc().unwrap_or_default();
                match (plan::answer(&self.said), &mut self.plan) {
                    (Some(answer), Some(plan)) => {
                        plan.merge(answer, utc);
                        self.write(out);
                    }
                    _ if self.failed.is_some() => {}
                    _ => self.failed = Some("The planner answered without a plan.".into()),
                }
                if let Some(why) = self.wanted.take() {
                    self.run(why, out);
                }
            }
            _ => {}
        }
    }

    fn pressed(&mut self, what: &str, out: &mut Vec<Cmd>) {
        if let Some(id) = what.strip_prefix("toggle:") {
            if let Some(plan) = &mut self.plan {
                plan.toggle(id);
            }
            return self.write(out);
        }
        match what {
            "plan" => self.ask(Why::Asked, out),
            "stop" if self.running.is_some() => out.push(Cmd::Agent(PLANNER, Command::Cancel)),
            "clear-done" => {
                if let Some(plan) = &mut self.plan {
                    plan.todos.retain(|todo| !todo.done);
                }
                self.write(out);
            }
            _ => {}
        }
    }

    fn write(&self, out: &mut Vec<Cmd>) {
        if let (Some(day), Some(plan)) = (self.day, &self.plan) {
            out.push(Cmd::Write { path: file(day), text: serde_json::to_string_pretty(plan).unwrap_or_default() });
        }
    }

    /// Minutes into the day, now.
    fn minute(&self) -> i64 {
        self.wall().map_or(0, |wall| wall.rem_euclid(DAY) / 60)
    }

    fn head(&self) -> Node {
        let mut head = div().pad(16, 10).gap(6);
        let title = self.day.map_or("Today".into(), |day| {
            let (_, month, date) = civil(day);
            format!("{} {date} {}", WEEKDAY_NAMES[weekday(day)], MONTHS[month as usize - 1])
        });
        head = head.child(text(title).bold().size(18));
        let plan = self.plan.as_ref();
        match (&self.running, plan) {
            (Some(_), _) => {
                let doing = self.doing.as_deref().map_or("Planning…".to_string(), |doing| format!("Planning… {doing}"));
                head = head.child(div().row().gap(12).center().child(text(doing).color(Color::Accent).grow()).child(button("Stop", "stop")));
            }
            (None, Some(plan)) if !plan.summary.is_empty() => head = head.child(text(plan.summary.clone()).color(Color::Muted)),
            _ => {}
        }
        if let Some(checked) = plan.and_then(|plan| plan.checked).filter(|_| self.running.is_none()) {
            let offset = self.clock.map_or(0, |(_, _, offset)| offset as i64 * 60);
            let mut said = format!("Planned at {}", clock(checked + offset));
            if self.set_up {
                said.push_str(&format!(" · it looks again around {}", clock(checked + offset + EVERY)));
            }
            head = head.child(text(said).size(12).color(Color::Dim));
        }
        if !self.set_up {
            let about = "Today reads your mail and calendar with tau's tools, only reading, and plans your day: what's at a set time, and what to do. \
                         Once it's planned a day, it keeps the plan up to date by itself: each morning from six, and every two hours through the day.";
            head = head.child(text(about).color(Color::Muted)).child(div().row().child(button("Plan my day", "plan")));
        }
        if let Some(question) = plan.and_then(|plan| plan.question.as_ref()) {
            head = head.child(text(format!("The planner asks: {question} (answer below, with ⌘↵)")).color(Color::Warning));
        }
        if let Some(failed) = &self.failed {
            head = head.child(text(failed.clone()).color(Color::Danger));
        }
        head.into()
    }

    fn fixed(&self) -> Node {
        let mut section = div().pad(16, 6).gap(2).child(text("At set times").bold().color(Color::Muted));
        let fixed = self.plan.as_ref().map(|plan| plan.fixed.as_slice()).unwrap_or_default();
        if fixed.is_empty() {
            return section.child(text("Nothing today.").color(Color::Dim)).into();
        }
        let now = self.minute();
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
        let Some(plan) = &self.plan else { return div().into() };
        let left = plan.left();
        let heading = if plan.todos.is_empty() { "To do".to_string() } else { format!("To do · {left} left") };
        let mut section = div().pad(16, 6).gap(2).child(text(heading).bold().color(Color::Muted));
        if plan.todos.is_empty() {
            return section.child(text("Nothing to do yet.").color(Color::Dim)).into();
        }
        for todo in &plan.todos {
            let about: Vec<&str> = [todo.why.as_str(), todo.from.as_str()].into_iter().filter(|part| !part.is_empty()).collect();
            let mut what = div().grow().gap(1).child(text(todo.title.clone()).color(if todo.done { Color::Dim } else { Color::Foreground }));
            if !about.is_empty() && !todo.done {
                what = what.child(text(about.join(" · ")).size(12).color(Color::Dim));
            }
            let when: Vec<String> = todo.at.iter().cloned().chain(todo.minutes.map(|minutes| format!("{minutes} min"))).collect();
            let row = div()
                .row()
                .gap(10)
                .center()
                .pad(10, 4)
                .round(4)
                .hover(Color::Surface)
                .press(format!("toggle:{}", todo.id))
                .child(text(if todo.done { "✓" } else { "○" }).width(16).color(if todo.done { Color::Success } else { Color::Muted }))
                .child(what)
                .child(text(when.join(" · ")).color(Color::Dim));
            section = section.child(row);
        }
        section.into()
    }

    /// For the status bar: what's on or next, and a notice when something's about to start or
    /// the planner asks something.
    fn presence(&self) -> Presence {
        let action = |id: &str, name: &str| Action { id: id.into(), name: name.into(), about: String::new() };
        let mut actions = vec![action("plan", "Plan the day again")];
        if self.plan.as_ref().is_some_and(|plan| plan.todos.iter().any(|todo| todo.done)) {
            actions.push(action("clear-done", "Remove the done to-dos"));
        }
        let Some(plan) = &self.plan else { return Presence { actions, ..Presence::default() } };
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

fn button(label: &str, press: &str) -> Node {
    div().pad(10, 3).round(4).border(Color::Border).hover(Color::Surface).press(press).child(text(label)).into()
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

fn clock(at: i64) -> String {
    let seconds = at.rem_euclid(DAY);
    format!("{:02}:{:02}", seconds / 3600, seconds % 3600 / 60)
}

tau_sdk::app!(Today);

#[cfg(test)]
mod tests;

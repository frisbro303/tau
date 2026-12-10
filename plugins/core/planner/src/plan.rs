//! A day's plan, as it's kept in its file (`~/.tau/planner/<date>.json`): the fixed events, the
//! to-dos, and what the planner last said. What the planner answers is merged into it: the
//! events are its, the to-dos its too but for what the user did or added themselves.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub date: String,
    /// When the planner last went through it: seconds since 1970.
    #[serde(default)]
    pub checked: Option<i64>,
    #[serde(default)]
    pub summary: String,
    /// What the planner asks the user, if anything.
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default)]
    pub todos: Vec<Todo>,
}

/// At a time that's set: a meeting, an appointment, a train.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fixed {
    #[serde(default)]
    pub id: String,
    /// The moment, in UTC (`2026-12-15T18:00:00Z`), shown in the computer's time zone; none, all day.
    #[serde(default)]
    pub start: Option<String>,
    #[serde(default)]
    pub end: Option<String>,
    pub title: String,
    #[serde(default, rename = "where")]
    pub place: String,
    #[serde(default)]
    pub from: String,
    /// The user's own, not the planner's.
    #[serde(default)]
    pub mine: bool,
}

/// To be done some time: a reply, a call to make, a form.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    #[serde(default)]
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub minutes: Option<u32>,
    /// A time the planner suggests, between the fixed ones: `HH:MM`.
    #[serde(default)]
    pub at: Option<String>,
    #[serde(default)]
    pub done: bool,
    /// The user's own, not the planner's.
    #[serde(default)]
    pub mine: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
}

/// What the planner answered: the JSON object it ends with, a plan for each day it planned
/// (or, of an older answer, today's alone, at its top).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Answer {
    #[serde(default)]
    pub days: Vec<Day>,
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default)]
    pub todos: Vec<Todo>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Day {
    pub date: String,
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default)]
    pub todos: Vec<Todo>,
}

impl Answer {
    /// Each day's plan, `today`'s from the top if it isn't among them.
    pub fn days(&mut self, today: &str) -> Vec<Day> {
        let mut days = std::mem::take(&mut self.days);
        if !days.iter().any(|day| day.date == today) && (!self.fixed.is_empty() || !self.todos.is_empty()) {
            days.push(Day { date: today.into(), fixed: std::mem::take(&mut self.fixed), todos: std::mem::take(&mut self.todos) });
        }
        days
    }
}

/// The plan in what the planner said: in a ```json fence, or the outermost braces.
pub fn answer(said: &str) -> Option<Answer> {
    let fenced = said.rfind("```json").and_then(|at| {
        let rest = &said[at + 7..];
        rest.find("```").map(|end| &rest[..end])
    });
    let braced = || Some(&said[said.find('{')?..=said.rfind('}')?]);
    serde_json::from_str(fenced.or_else(braced)?.trim()).ok()
}

/// Its id, or one made of its title.
fn named(id: &str, title: &str) -> String {
    if !id.trim().is_empty() {
        return id.trim().to_string();
    }
    let slug: String = title.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    slug.split('-').filter(|part| !part.is_empty()).take(6).collect::<Vec<_>>().join("-")
}

impl Plan {
    /// What the planner planned for the day, at `now`: its events, and its to-dos with what the
    /// user checked kept; what they did or added that it left out stays too, after.
    pub fn merge(&mut self, day: Day, now: i64) {
        let mut fixed = day.fixed;
        for event in &mut fixed {
            event.id = named(&event.id, &event.title);
            event.mine = self.fixed.iter().any(|had| had.id == event.id && had.mine);
        }
        let mine: Vec<Fixed> = self.fixed.iter().filter(|had| had.mine && !fixed.iter().any(|event| event.id == had.id)).cloned().collect();
        fixed.extend(mine);
        fixed.sort_by(|a, b| a.start.cmp(&b.start));
        let mut todos: Vec<Todo> = vec![];
        for mut todo in day.todos {
            todo.id = named(&todo.id, &todo.title);
            if todos.iter().any(|had| had.id == todo.id) {
                continue;
            }
            if let Some(had) = self.todos.iter().find(|had| had.id == todo.id) {
                (todo.done, todo.mine) = (had.done, had.mine);
                todo.since = todo.since.or(had.since.clone());
            }
            todos.push(todo);
        }
        let kept: Vec<Todo> = self.todos.iter().filter(|had| (had.done || had.mine) && !todos.iter().any(|todo| todo.id == had.id)).cloned().collect();
        todos.extend(kept);
        (self.fixed, self.todos, self.checked) = (fixed, todos, Some(now));
    }

    /// One of the user's own.
    pub fn add(&mut self, title: &str) {
        let mut id = format!("mine-{}", named("", title));
        while self.todos.iter().any(|todo| todo.id == id) {
            id.push('-');
        }
        self.todos.push(Todo { id, title: title.trim().to_string(), mine: true, ..Todo::default() });
    }

    /// What the user asked for from a chat (`add`'s input): a to-do, or a fixed event if it
    /// has an end or says so.
    pub fn take(&mut self, asked: &serde_json::Value) {
        let field = |name: &str| asked[name].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_string);
        let Some(title) = field("title") else { return };
        let fixed = asked["kind"] == "fixed" || field("end").is_some();
        if fixed {
            let mut id = format!("mine-{}", named("", &title));
            while self.fixed.iter().any(|event| event.id == id) {
                id.push('-');
            }
            let place = field("where").unwrap_or_default();
            self.fixed.push(Fixed { id, start: field("start").or(field("at")), end: field("end"), title, place, from: "You".into(), mine: true });
            self.fixed.sort_by(|a, b| a.start.cmp(&b.start));
            return;
        }
        self.add(&title);
        if let Some(todo) = self.todos.last_mut() {
            (todo.why, todo.at, todo.minutes) = (field("why").unwrap_or_default(), field("at").or(field("start")), asked["minutes"].as_u64().map(|minutes| minutes as u32));
        }
    }

    pub fn pull(&mut self, said: &str) -> Option<Item> {
        let said = said.trim().to_lowercase();
        let titles = self.todos.iter().map(|todo| (&todo.id, &todo.title)).chain(self.fixed.iter().map(|event| (&event.id, &event.title)));
        let names: Vec<(String, String)> = titles.map(|(id, title)| (id.clone(), title.to_lowercase())).collect();
        let id = names
            .iter()
            .find(|(id, title)| *id == said || *title == said)
            .or_else(|| Some(names.iter().filter(|(_, title)| title.contains(&said)).collect::<Vec<_>>()).filter(|found| found.len() == 1).map(|found| found[0]))?
            .0
            .clone();
        if let Some(at) = self.todos.iter().position(|todo| todo.id == id) {
            return Some(Item::Todo(self.todos.remove(at)));
        }
        let at = self.fixed.iter().position(|event| event.id == id)?;
        Some(Item::Fixed(self.fixed.remove(at)))
    }

    pub fn put(&mut self, item: Item) {
        match item {
            Item::Todo(mut todo) => {
                while self.todos.iter().any(|had| had.id == todo.id) {
                    todo.id.push('-');
                }
                (todo.mine, todo.at) = (true, None);
                self.todos.push(todo);
            }
            Item::Fixed(mut event) => {
                while self.fixed.iter().any(|had| had.id == event.id) {
                    event.id.push('-');
                }
                event.mine = true;
                self.fixed.push(event);
                self.fixed.sort_by(|a, b| a.start.cmp(&b.start));
            }
        }
    }

    pub fn carry(&mut self, todos: Vec<Todo>) {
        let mut brought: Vec<Todo> = vec![];
        for mut todo in todos {
            if self.todos.iter().chain(&brought).any(|had| had.id == todo.id) {
                continue;
            }
            (todo.mine, todo.at) = (true, None);
            brought.push(todo);
        }
        brought.append(&mut self.todos);
        self.todos = brought;
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some(todo) = self.todos.iter_mut().find(|todo| todo.id == id) {
            todo.done = !todo.done;
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.todos.retain(|todo| todo.id != id);
    }

    /// What's left to do.
    pub fn left(&self) -> usize {
        self.todos.iter().filter(|todo| !todo.done).count()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Todo(Todo),
    Fixed(Fixed),
}

impl Item {
    pub fn title(&self) -> &str {
        match self {
            Item::Todo(todo) => &todo.title,
            Item::Fixed(event) => &event.title,
        }
    }
}

/// `HH:MM` as minutes into the day.
pub fn minutes(at: &str) -> Option<i64> {
    let (hours, minutes) = at.trim().split_once(':')?;
    Some(hours.parse::<i64>().ok()? * 60 + minutes.get(..2).unwrap_or(minutes).parse::<i64>().ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn todo(id: &str, title: &str) -> Todo {
        Todo { id: id.into(), title: title.into(), ..Todo::default() }
    }

    #[test]
    fn the_plan_is_found_in_what_the_planner_said() {
        let said = "I went through 14 messages.\n```json\n{\"days\": [{\"date\": \"2026-12-08\", \"fixed\": [{\"start\": \"10:00\", \"title\": \"Standup\"}]}], \"todos\": [{\"title\": \"Reply to Anna\"}], \"summary\": \"A light day\"}\n```";
        let mut found = answer(said).unwrap();
        let days = found.days("2026-12-07");
        assert_eq!((days[0].fixed[0].title.as_str(), days[1].date.as_str(), days[1].todos[0].title.as_str()), ("Standup", "2026-12-07", "Reply to Anna"));
        assert_eq!(found.summary, "A light day");
        assert_eq!(answer("Here: {\"todos\": []} done").unwrap().todos, []);
        assert!(answer("no plan").is_none());
    }

    #[test]
    fn what_the_user_did_or_added_stays_when_the_planner_plans_again() {
        let mut plan = Plan { todos: vec![todo("anna", "Reply to Anna"), todo("bank", "Call the bank"), todo("old", "Answer Bo")], ..Plan::default() };
        plan.toggle("bank");
        plan.add("Buy milk");
        let day = Day { todos: vec![todo("anna", "Reply to Anna about Friday"), todo("", "Send the form")], ..Day::default() };
        plan.merge(day, 100);
        let titles: Vec<&str> = plan.todos.iter().map(|todo| todo.title.as_str()).collect();
        assert_eq!(titles, ["Reply to Anna about Friday", "Send the form", "Call the bank", "Buy milk"], "Answer Bo was dealt with: it's gone");
        assert_eq!(plan.todos[1].id, "send-the-form");
        assert!(plan.todos[2].done && plan.todos[3].mine && plan.checked == Some(100));
        assert_eq!(plan.left(), 3);
        assert_eq!(minutes("09:30"), Some(570));
    }
}

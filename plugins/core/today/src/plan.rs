//! A day's plan, as it's kept in its file (`~/.tau/today/<date>.json`): the fixed events, the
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
    /// `HH:MM`, local; none, all day.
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
}

/// What the planner answered: the JSON object it ends with.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Answer {
    #[serde(default)]
    pub fixed: Vec<Fixed>,
    #[serde(default)]
    pub todos: Vec<Todo>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub summary: String,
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
    /// What the planner answered, at `now`: its events, and its to-dos with what the user
    /// checked kept; what they did or added that it left out stays too, after.
    pub fn merge(&mut self, answer: Answer, now: i64) {
        let mut fixed = answer.fixed;
        for event in &mut fixed {
            event.id = named(&event.id, &event.title);
            event.mine = self.fixed.iter().any(|had| had.id == event.id && had.mine);
        }
        let mine: Vec<Fixed> = self.fixed.iter().filter(|had| had.mine && !fixed.iter().any(|event| event.id == had.id)).cloned().collect();
        fixed.extend(mine);
        fixed.sort_by(|a, b| a.start.cmp(&b.start));
        let mut todos: Vec<Todo> = vec![];
        for mut todo in answer.todos {
            todo.id = named(&todo.id, &todo.title);
            if todos.iter().any(|had| had.id == todo.id) {
                continue;
            }
            if let Some(had) = self.todos.iter().find(|had| had.id == todo.id) {
                (todo.done, todo.mine) = (had.done, had.mine);
            }
            todos.push(todo);
        }
        let kept: Vec<Todo> = self.todos.iter().filter(|had| (had.done || had.mine) && !todos.iter().any(|todo| todo.id == had.id)).cloned().collect();
        todos.extend(kept);
        (self.fixed, self.todos, self.question, self.summary, self.checked) = (fixed, todos, answer.question.filter(|q| !q.trim().is_empty()), answer.summary, Some(now));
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
        let said = "I went through 14 messages.\n```json\n{\"fixed\": [{\"start\": \"10:00\", \"title\": \"Standup\"}], \"todos\": [{\"title\": \"Reply to Anna\"}], \"summary\": \"A light day\"}\n```";
        let found = answer(said).unwrap();
        assert_eq!((found.fixed[0].title.as_str(), found.todos[0].title.as_str(), found.summary.as_str()), ("Standup", "Reply to Anna", "A light day"));
        assert_eq!(answer("Here: {\"todos\": []} done").unwrap().todos, []);
        assert!(answer("no plan").is_none());
    }

    #[test]
    fn what_the_user_did_or_added_stays_when_the_planner_plans_again() {
        let mut plan = Plan { todos: vec![todo("anna", "Reply to Anna"), todo("bank", "Call the bank"), todo("old", "Answer Bo")], ..Plan::default() };
        plan.toggle("bank");
        plan.add("Buy milk");
        let answer = Answer { todos: vec![todo("anna", "Reply to Anna about Friday"), todo("", "Send the form")], question: Some(" ".into()), ..Answer::default() };
        plan.merge(answer, 100);
        let titles: Vec<&str> = plan.todos.iter().map(|todo| todo.title.as_str()).collect();
        assert_eq!(titles, ["Reply to Anna about Friday", "Send the form", "Call the bank", "Buy milk"], "Answer Bo was dealt with: it's gone");
        assert_eq!(plan.todos[1].id, "send-the-form");
        assert!(plan.todos[2].done && plan.todos[3].mine && plan.question.is_none() && plan.checked == Some(100));
        assert_eq!(plan.left(), 3);
        assert_eq!(minutes("09:30"), Some(570));
    }
}

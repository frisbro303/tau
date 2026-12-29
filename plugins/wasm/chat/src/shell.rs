//! Commands the user runs themselves (`!`), each shown as a call of its own, and the line they
//! write finished with Tab.

use serde_json::Value;
use tau_protocol::Cmd;
use tau_protocol::calls::{self, Call};

use crate::items::{Item, Tool};
use crate::{Chat, Completions, SHELL, text};

impl Chat {
    /// A command the user runs themselves, shown as a call of its own.
    pub(crate) fn shell(&mut self, command: String) {
        let id = format!("{SHELL}{}", self.calls_made());
        let bash = calls::shell::Bash { command: command.clone(), ..calls::shell::Bash::default() };
        self.push(Item::Tool(Tool {
            id: id.clone(),
            name: "!".into(),
            command: Some(calls::shell::Bash::COMMAND.into()),
            input: serde_json::to_value(&bash).unwrap_or_default(),
            summary: command,
            image: false,
            output: None,
            diff: None,
            open: false,
            started: self.now,
            took: None,
        }));
        let ran = {
            let id = id.clone();
            move |chat: &mut Chat, said: Result<Value, tau_protocol::Error>, _: &mut Vec<Cmd>| {
                chat.shells.remove(&id);
                chat.tool_result(id, text(&said), said.is_err(), false);
            }
        };
        let task = self.using(bash, ran);
        self.shells.insert(id, task);
    }

    fn calls_made(&self) -> usize {
        self.items.iter().filter(|item| matches!(item, Item::Tool(tool) if tool.id.starts_with(SHELL))).count() + 1
    }

    pub(crate) fn completed(&mut self, line: String, from: usize, options: Vec<String>, out: &mut Vec<Cmd>) {
        let Some(head) = self.typed.strip_suffix(&line).filter(|head| head.trim_start() == "!") else { return };
        let (base, word) = line.split_at(from.min(line.len()));
        let base = format!("{head}{base}");
        self.completions = None;
        match &options[..] {
            [] => {}
            [only] => {
                let space = if only.ends_with('/') { "" } else { " " };
                self.set_field(format!("{base}{only}{space}"), out);
            }
            _ => {
                let common = common_prefix(&options);
                if common.len() > word.len() {
                    self.set_field(format!("{base}{common}"), out);
                }
                self.completions = Some(Completions { base, options, picked: None });
            }
        }
    }

    pub(crate) fn step(&mut self, forward: bool, out: &mut Vec<Cmd>) {
        let Some(completions) = &mut self.completions else { return };
        let count = completions.options.len();
        let picked = match (completions.picked, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
        };
        completions.picked = Some(picked);
        let text = format!("{}{}", completions.base, completions.options[picked]);
        self.set_field(text, out);
    }

    pub(crate) fn shelling(&self) -> bool {
        self.items.iter().any(|item| matches!(item, Item::Tool(tool) if tool.id.starts_with(SHELL) && tool.output.is_none()))
    }
}

pub(crate) fn common_prefix(options: &[String]) -> String {
    let first = &options[0];
    let mut len = first.len();
    for option in &options[1..] {
        len = first.char_indices().zip(option.chars()).find(|((_, a), b)| a != b).map_or(len.min(option.len()), |((at, _), _)| at.min(len));
    }
    first[..len].to_string()
}

pub(crate) fn shown_name(option: &str) -> &str {
    let trimmed = option.strip_suffix('/').unwrap_or(option);
    match trimmed.rfind('/') {
        Some(at) => &option[at + 1..],
        None => option,
    }
}

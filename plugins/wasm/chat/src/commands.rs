use tau_protocol::{Action, Model};

pub const COMMANDS: &[(&str, &str)] = &[
    ("clear", "Start over: a new conversation"),
    ("copy", "Copy the last reply's Typst source"),
    ("jobs", "Background jobs: list them, see their output, kill them"),
    ("plugins", "List the plugins, their tools, and what they may do"),
    ("prompt", "Edit tau's prompt: who it is and how it works (~/.tau/prompt.md)"),
];

pub fn actions(models: &[Model], current: &str, mode: crate::Mode, reads_pass: bool) -> Vec<Action> {
    let mut all: Vec<Action> = COMMANDS.iter().map(|(id, name)| Action { id: id.to_string(), name: name.to_string(), about: String::new() }).collect();
    let (id, name) = match mode {
        crate::Mode::Manual => ("mode auto", "Auto mode: run tools without asking"),
        crate::Mode::Auto => ("mode manual", "Manual mode: ask before each tool call"),
    };
    all.push(Action { id: id.into(), name: name.into(), about: "⇧Tab in the chat".into() });
    if mode == crate::Mode::Manual {
        let reads = if reads_pass { "Manual mode: ask before reads too" } else { "Manual mode: let reads pass without asking" };
        all.push(Action { id: "reads".into(), name: reads.into(), about: "read, web search, skills".into() });
    }
    all.extend(models.iter().filter(|model| model.full() != current && model.id != current).map(|model| Action {
        id: format!("model {}", model.full()),
        name: format!("Switch to {}", if model.name.is_empty() { model.full() } else { model.name.clone() }),
        about: model.full(),
    }));
    all
}

pub fn parse(id: &str) -> Option<(&'static str, String)> {
    let (name, arg) = id.trim().split_once(' ').unwrap_or((id.trim(), ""));
    let name = COMMANDS.iter().map(|(name, _)| *name).chain(["model", "mode", "reads"]).find(|known| *known == name)?;
    Some((name, arg.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models() -> Vec<Model> {
        [("claude", "opus"), ("claude", "sonnet"), ("ollama", "qwen3:8b")]
            .iter()
            .map(|(p, m)| Model { provider: p.to_string(), id: m.to_string(), name: m.to_string(), about: String::new() })
            .collect()
    }

    #[test]
    fn its_commands_are_listed_for_taus_but_not_the_model_it_is_on() {
        let all = actions(&models(), "claude/opus", crate::Mode::Auto, false);
        let ids: Vec<&str> = all.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["clear", "copy", "jobs", "plugins", "prompt", "mode manual", "model claude/sonnet", "model ollama/qwen3:8b"]);
        assert_eq!(all[6].name, "Switch to sonnet");
        assert_eq!(parse(ids[6]), Some(("model", "claude/sonnet".into())));
        assert_eq!(parse("clear"), Some(("clear", String::new())));
        assert_eq!(parse("clearly"), None);
        assert_eq!(parse("relaunch"), None, "tau's own");
    }
}

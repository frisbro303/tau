//! The prompt's commands (`/clear`, `/model …`), and completing them: typing `/` lists
//! them, narrowing as it goes, and a command's argument is offered the same way.

use tau_agent::Model;

/// What a command takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Args {
    None,
    /// A model the login can use.
    Model,
}

/// A command: its name, what it's for, and what it takes.
pub struct Command {
    pub name: &'static str,
    pub about: &'static str,
    pub args: Args,
}

pub const COMMANDS: &[Command] = &[
    Command { name: "clear", about: "start over: a new conversation", args: Args::None },
    Command { name: "copy", about: "copy the last reply's Typst source", args: Args::None },
    Command { name: "jobs", about: "list the background jobs", args: Args::None },
    Command { name: "model", about: "switch model, going on with the conversation", args: Args::Model },
];

/// What `args` can be: (what's typed, what it is).
fn options(args: Args, models: &[Model]) -> Vec<(String, String)> {
    match args {
        Args::None => vec![],
        Args::Model => models.iter().map(|m| (m.id.clone(), format!("{} · {}", m.name, m.about))).collect(),
    }
}

/// A way to complete what's typed: what it becomes, what's shown, and what it's for.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub text: String,
    pub label: String,
    pub about: String,
    /// Whether it's whole as it is (ready to run), or wants an argument still.
    pub complete: bool,
}

/// How what's typed could go on, if it's a command being typed (`models`: the ones there are).
pub fn suggestions(typed: &str, models: &[Model]) -> Vec<Suggestion> {
    let Some(rest) = typed.strip_prefix('/') else { return vec![] };
    match rest.split_once(' ') {
        // The command's name.
        None => COMMANDS
            .iter()
            .filter(|c| c.name.starts_with(rest))
            .map(|c| {
                let takes = c.args != Args::None;
                Suggestion {
                    text: format!("/{}{}", c.name, if takes { " " } else { "" }),
                    label: format!("/{}", c.name),
                    about: c.about.to_string(),
                    complete: !takes,
                }
            })
            .collect(),
        // Its argument.
        Some((name, arg)) => {
            let Some(command) = COMMANDS.iter().find(|c| c.name == name) else { return vec![] };
            options(command.args, models)
                .into_iter()
                .filter(|(a, _)| a.starts_with(arg.trim_start()) && a != arg.trim())
                .map(|(a, about)| Suggestion { text: format!("/{name} {a}"), label: a, about, complete: true })
                .collect()
        }
    }
}

/// `typed` as a command to run: its name and argument, if it's one.
pub fn parse(typed: &str) -> Option<(&'static str, String)> {
    let rest = typed.trim().strip_prefix('/')?;
    let (name, arg) = rest.split_once(' ').unwrap_or((rest, ""));
    let command = COMMANDS.iter().find(|c| c.name == name)?;
    Some((command.name, arg.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models() -> Vec<Model> {
        ["opus", "sonnet", "claude-opus-5-5"].iter().map(|m| Model { id: m.to_string(), resolved: None, name: m.to_string(), about: String::new() }).collect()
    }

    fn suggestions(typed: &str) -> Vec<Suggestion> {
        super::suggestions(typed, &models())
    }

    #[test]
    fn commands_complete_and_so_do_their_arguments() {
        let all: Vec<String> = suggestions("/").into_iter().map(|s| s.label).collect();
        assert_eq!(all, ["/clear", "/copy", "/jobs", "/model"]);
        let c: Vec<String> = suggestions("/c").into_iter().map(|s| s.text).collect();
        assert_eq!(c, ["/clear", "/copy"]);
        let model = &suggestions("/mo")[0];
        assert_eq!((model.text.as_str(), model.complete), ("/model ", false), "a command with arguments waits for one");
        let opus: Vec<String> = suggestions("/model o").into_iter().map(|s| s.text).collect();
        assert_eq!(opus, ["/model opus"], "the login's models, aliases and all");
        assert!(suggestions("/model claude-opus-5-5").is_empty(), "nothing left to complete");
        assert!(suggestions("hello").is_empty() && suggestions("/nothing").is_empty());
        assert_eq!(parse("/model claude-haiku-5-5"), Some(("model", "claude-haiku-5-5".into())));
        assert_eq!(parse("/clear"), Some(("clear", String::new())));
        assert_eq!(parse("/clearly"), None);
    }
}

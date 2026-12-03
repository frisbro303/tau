//! The prompt's commands (`/clear`, `/model …`), and completing them: typing `/` lists
//! them, narrowing as it goes, and a command's argument is offered the same way.

/// A command: its name, what it's for, and the arguments it can take (none: it takes none).
pub struct Command {
    pub name: &'static str,
    pub about: &'static str,
    pub args: fn() -> Vec<String>,
}

fn none() -> Vec<String> {
    vec![]
}

fn models() -> Vec<String> {
    tau_agent::MODELS.iter().map(|m| m.to_string()).collect()
}

pub const COMMANDS: &[Command] = &[
    Command { name: "clear", about: "start over: a new conversation", args: none },
    Command { name: "copy", about: "copy the last reply's Typst source", args: none },
    Command { name: "jobs", about: "list the background jobs", args: none },
    Command { name: "model", about: "switch model, going on with the conversation", args: models },
];

/// A way to complete what's typed: what it becomes, what's shown, and what it's for.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub text: String,
    pub label: String,
    pub about: String,
    /// Whether it's whole as it is (ready to run), or wants an argument still.
    pub complete: bool,
}

/// How what's typed could go on, if it's a command being typed.
pub fn suggestions(typed: &str) -> Vec<Suggestion> {
    let Some(rest) = typed.strip_prefix('/') else { return vec![] };
    match rest.split_once(' ') {
        // The command's name.
        None => COMMANDS
            .iter()
            .filter(|c| c.name.starts_with(rest))
            .map(|c| {
                let takes = !(c.args)().is_empty();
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
            (command.args)()
                .into_iter()
                .filter(|a| a.starts_with(arg.trim_start()) && a != arg.trim())
                .map(|a| Suggestion { text: format!("/{name} {a}"), label: a, about: String::new(), complete: true })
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

    #[test]
    fn commands_complete_and_so_do_their_arguments() {
        let all: Vec<String> = suggestions("/").into_iter().map(|s| s.label).collect();
        assert_eq!(all, ["/clear", "/copy", "/jobs", "/model"]);
        let c: Vec<String> = suggestions("/c").into_iter().map(|s| s.text).collect();
        assert_eq!(c, ["/clear", "/copy"]);
        let model = &suggestions("/mo")[0];
        assert_eq!((model.text.as_str(), model.complete), ("/model ", false), "a command with arguments waits for one");
        let opus: Vec<String> = suggestions("/model claude-o").into_iter().map(|s| s.text).collect();
        assert_eq!(opus, ["/model claude-opus-5-5"]);
        assert!(suggestions("/model claude-opus-5-5").is_empty(), "nothing left to complete");
        assert!(suggestions("hello").is_empty() && suggestions("/nothing").is_empty());
        assert_eq!(parse("/model claude-haiku-5-5"), Some(("model", "claude-haiku-5-5".into())));
        assert_eq!(parse("/clear"), Some(("clear", String::new())));
        assert_eq!(parse("/clearly"), None);
    }
}

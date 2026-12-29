//! `ghost`, a plugin built into tau: what's likely typed next in code, the rest of the line at
//! the cursor, written by a small, fast model (Claude Haiku, asked through `agent.ask`, with the
//! Anthropic API key) from what's around it. The editor shows it grey till it's taken.

use serde_json::{Value, json};
use tau_protocol::{Cmd, Command, Flags, Manifest, Msg, View};
use tau_sdk::tasks::{self, uses};
use tau_sdk::{App, command};

#[derive(Default)]
pub struct Ghost;

impl App for Ghost {
    fn manifest() -> Manifest {
        let provides = vec![Command {
            hidden: true,
            ..command(
                "complete",
                "The rest of the line at byte offset `at` in `text` (of the file `path`), as a model would go on: none, if nothing's \
                 clearly next.",
                json!({ "type": "object", "properties": {
                    "path": { "type": "string" },
                    "text": { "type": "string" },
                    "at": { "type": "integer" }
                }, "required": ["path", "text", "at"] }),
            )
        }];
        let uses = vec!["agent.ask".into()];
        Manifest { about: "send what's around the cursor in a file to Anthropic's API".into(), provides, uses, ..tau_sdk::manifest("ghost") }
    }

    fn init(_: Flags) -> (Self, Vec<Cmd>) {
        (Ghost, vec![])
    }

    fn update(&mut self, msg: Msg, _: u64) -> Vec<Cmd> {
        match msg {
            Msg::Used { call, command, input, .. } if command == "complete" => match asked(&input) {
                Ok(Some((ask, after))) => tasks::answer(call, async move {
                    let said = uses("agent.ask", ask).await.map_err(|why| if why.contains("no model") { NO_MODEL.to_string() } else { why })?;
                    Ok(Value::String(line(said.as_str().unwrap_or_default(), &after)))
                }),
                Ok(None) => return vec![tau_sdk::done(call, Err(NO_MODEL.into()))],
                Err(why) => return vec![tau_sdk::done(call, Err(why))],
            },
            Msg::Used { call, command, .. } => return vec![tau_sdk::done(call, Err(format!("there's no command `ghost.{command}`")))],
            _ => {}
        }
        vec![]
    }

    fn view(&self) -> View {
        View::default()
    }
}

/// Why there's nothing to complete with.
pub const NO_MODEL: &str = "no model for completions";

pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

/// How much of the text before and after the cursor is sent, at most.
const BEFORE: usize = 6000;
const AFTER: usize = 2000;

const INSTRUCTIONS: &str = "You complete code as it's typed, like an editor's inline suggestion. You're given a file \
with the cursor marked <cursor/>. Reply with only the text that comes right after the cursor, to the end of that \
line: what the programmer is most likely about to type, in their style. No explanation, no code fences, no text \
from before the cursor again, and nothing that's already after it on the line. If nothing is clearly next, reply \
with nothing.";

/// The model: `completion.model` in `~/.tau/settings.json` (`off`, none), else Haiku.
fn model() -> Option<String> {
    let model = tau_config::raw_value("completion").and_then(|c| c.get("model").and_then(|m| m.as_str()).map(str::to_string));
    Some(model.unwrap_or_else(|| DEFAULT_MODEL.to_string())).filter(|model| model != "off")
}

/// What the model's asked, for a `complete` of `input`, and what's after the cursor on its line;
/// none with no model.
fn asked(input: &Value) -> Result<Option<(Value, String)>, String> {
    let path = input["path"].as_str().ok_or("missing `path`")?;
    let text = input["text"].as_str().ok_or("missing `text`")?;
    let cursor = input["at"].as_u64().ok_or("missing `at`")? as usize;
    if cursor > text.len() || !text.is_char_boundary(cursor) {
        return Err("`at` isn't in the text".into());
    }
    let Some(model) = model() else { return Ok(None) };
    let start = floor(text, cursor.saturating_sub(BEFORE));
    let end = floor(text, (cursor + AFTER).min(text.len()));
    let prompt = format!("File: {path}\n\n{}<cursor/>{}", &text[start..cursor], &text[cursor..end]);
    let after = text[cursor..].lines().next().unwrap_or_default().to_string();
    Ok(Some((json!({ "model": model, "instructions": INSTRUCTIONS, "prompt": prompt, "line": true }), after)))
}

/// The first line of what the model said, as it goes after the cursor: without what's
/// after the cursor already, if it repeated that.
fn line(said: &str, after: &str) -> String {
    let said = said.trim_start_matches("```").lines().next().unwrap_or_default().trim_end();
    let rest = after.lines().next().unwrap_or_default().trim();
    match !rest.is_empty() && said.trim_end().ends_with(rest) {
        true => said[..said.len() - rest.len()].trim_end().to_string(),
        false => said.to_string(),
    }
}

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_the_first_line_is_kept_without_what_follows_already() {
        assert_eq!(super::line("x + 1)\nnext", ")"), "x + 1");
        assert_eq!(super::line("len()", ""), "len()");
        assert_eq!(super::line("", ""), "");
    }
}

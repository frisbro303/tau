//! What's likely typed next in code: the rest of the line at the cursor, written by a small,
//! fast model (Claude Haiku, with the Anthropic API key) from what's around it, shown grey till
//! it's taken.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use tau_agent::api;

pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";

/// How much of the text before and after the cursor is sent, at most.
const BEFORE: usize = 6000;
const AFTER: usize = 2000;

const INSTRUCTIONS: &str = "You complete code as it's typed, like an editor's inline suggestion. You're given a file \
with the cursor marked <cursor/>. Reply with only the text that comes right after the cursor, to the end of that \
line: what the programmer is most likely about to type, in their style. No explanation, no code fences, no text \
from before the cursor again, and nothing that's already after it on the line. If nothing is clearly next, reply \
with nothing.";

/// The model asked: `completion.model` in `~/.tau/settings.json` (`off`, none), else Haiku.
/// None without an API key.
fn client() -> Option<&'static Mutex<api::Client>> {
    static CLIENT: OnceLock<Option<Mutex<api::Client>>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let model = tau_config::raw_value("completion").and_then(|c| c.get("model").and_then(|m| m.as_str()).map(str::to_string));
            let model = model.unwrap_or_else(|| DEFAULT_MODEL.to_string());
            (model != "off").then_some(())?;
            Some(Mutex::new(api::Client::new(&api::key()?, &model)))
        })
        .as_ref()
}

/// Whether there's a model to ask.
pub fn available() -> bool {
    client().is_some()
}

/// The rest of the line at `cursor` in `text` (of the file `path`), as the model would go on.
pub fn complete(path: &str, text: &str, cursor: usize) -> Result<String, String> {
    let client = client().ok_or("no model for completions")?;
    let start = floor(text, cursor.saturating_sub(BEFORE));
    let end = floor(text, (cursor + AFTER).min(text.len()));
    let prompt = format!("File: {path}\n\n{}<cursor/>{}", &text[start..cursor], &text[cursor..end]);
    let cancel = AtomicBool::new(false);
    let mut said = String::new();
    let client = client.lock().map_err(|_| "the completer is stuck")?;
    client.ask(INSTRUCTIONS, &json!([]), &[json!({ "role": "user", "content": prompt })], &cancel, &mut |piece, thinking| {
        if !thinking {
            said.push_str(piece);
            if said.contains('\n') {
                cancel.store(true, Ordering::SeqCst);
            }
        }
    })?;
    Ok(line(&said, &text[cursor..]))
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

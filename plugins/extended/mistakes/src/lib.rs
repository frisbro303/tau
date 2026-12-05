//! Mistakes: what broke the typesetting of its owner's replies, kept by kind across sessions
//! (its plugin's memory), and told back as lessons for the model, the most common first.
//!
//! Its owner (chat) sends it `Untypeset` for each part of a reply that didn't typeset; it
//! tells its owner's agent of it (`Context`, `typst-failed`), and the lessons whenever they
//! change, and once it's recalled what it knew (`typst-lessons`). It shows nothing.

#[cfg(target_arch = "wasm32")]
mod guest;

use serde_json::{Value, json};
use tau_protocol::{Effect, Event, Message, Peer, Plugin};

/// How many kinds the lessons name.
const TOLD: usize = 6;
/// How many kinds are kept.
const KEPT: usize = 40;
/// How long an example is, at most, in characters.
const EXAMPLE: usize = 140;

#[derive(Clone, Debug, PartialEq)]
struct Kind {
    /// Typst's message, its particulars (what's quoted, numbers) left out.
    message: String,
    count: u64,
    /// The last that was so: the message as it was, and the text.
    why: String,
    example: String,
}

#[derive(Default)]
pub struct Mistakes {
    kinds: Vec<Kind>,
}

impl Plugin for Mistakes {
    fn name(&self) -> &str {
        "mistakes"
    }

    fn handle(&mut self, event: Event, _: u64) -> Vec<Effect> {
        let mut out = vec![];
        match event {
            Event::Recalled(memory) => {
                self.kinds = memory.and_then(|memory| serde_json::from_str::<Value>(&memory).ok()).map(|memory| load(&memory)).unwrap_or_default();
                self.tell(&mut out);
            }
            Event::Message { from: Peer::Owner, body: Message::Untypeset { text, why } } => {
                self.failed(&text, &why);
                out.push(Effect::Remember(self.memory().to_string()));
                out.push(context("typst-failed", FAILED, format!("- {why}: {}", text.trim()), false));
                self.tell(&mut out);
            }
            _ => {}
        }
        out
    }

    fn save(&self) -> Option<String> {
        None
    }
}

impl Mistakes {
    fn failed(&mut self, text: &str, why: &str) {
        for why in why.split("; ").filter(|why| !why.trim().is_empty()) {
            let message = general(why);
            let example = excerpt(text);
            match self.kinds.iter_mut().find(|kind| kind.message == message) {
                Some(kind) => (kind.count, kind.why, kind.example) = (kind.count + 1, why.into(), example),
                None => self.kinds.push(Kind { message, count: 1, why: why.into(), example }),
            }
        }
        self.kinds.sort_by_key(|kind| std::cmp::Reverse(kind.count));
        self.kinds.truncate(KEPT);
    }

    fn tell(&self, out: &mut Vec<Effect>) {
        if let Some(lessons) = self.lessons() {
            out.push(context("typst-lessons", "", lessons, true));
        }
    }

    /// The most common kinds, each with its example, and how to avoid it if that's known.
    fn lessons(&self) -> Option<String> {
        if self.kinds.is_empty() {
            return None;
        }
        let mut said = String::from("Typst mistakes that broke your replies before (they were shown as source, not typeset), the most common first:");
        for kind in self.kinds.iter().take(TOLD) {
            said.push_str(&format!("\n- “{}” ({}×), in: {}", kind.why, kind.count, kind.example));
            if let Some(fix) = fix(&kind.message, &kind.example) {
                said.push_str(&format!("\n  {fix}"));
            }
        }
        Some(said)
    }

    fn memory(&self) -> Value {
        let kinds: Vec<Value> = self.kinds.iter().map(|k| json!({ "message": k.message, "count": k.count, "why": k.why, "example": k.example })).collect();
        json!({ "kinds": kinds })
    }
}

/// What its owner's agent is told of what didn't typeset.
const FAILED: &str = "These parts of your replies didn't typeset; the user saw their source instead:";

fn context(tag: &str, about: &str, text: String, alone: bool) -> Effect {
    Effect::Send { to: Peer::Owner, body: Message::Context { tag: tag.into(), about: about.into(), text, alone } }
}

fn load(memory: &Value) -> Vec<Kind> {
    let kinds = memory["kinds"].as_array().into_iter().flatten();
    kinds
        .filter_map(|k| {
            Some(Kind {
                message: k["message"].as_str()?.into(),
                count: k["count"].as_u64()?,
                why: k["why"].as_str().unwrap_or_default().into(),
                example: k["example"].as_str().unwrap_or_default().into(),
            })
        })
        .collect()
}

/// `why` without its particulars: what's in backticks or quotes, numbers, and a name it ends on
/// (`unknown variable: frac`).
fn general(why: &str) -> String {
    let why = why.trim();
    let why = match why.rsplit_once(": ") {
        Some((kind, name)) if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.') => format!("{kind}: …"),
        _ => why.to_string(),
    };
    let mut out = String::new();
    let mut quoted: Option<char> = None;
    let mut digits = false;
    for c in why.to_lowercase().chars() {
        match quoted {
            Some(end) if c == end => {
                out.push('…');
                out.push(c);
                quoted = None;
            }
            Some(_) => {}
            None if matches!(c, '`' | '"') => {
                out.push(c);
                quoted = Some(c);
            }
            None if c.is_ascii_digit() => {
                if !digits {
                    out.push('#');
                }
                digits = true;
                continue;
            }
            None => out.push(c),
        }
        digits = false;
    }
    out
}

/// `text` on one line, and short.
fn excerpt(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = flat.chars().take(EXAMPLE).collect();
    let cut = if short.len() < flat.len() { "…" } else { "" };
    format!("`{}{cut}`", short.replace('`', "'"))
}

/// How to avoid a kind, for those whose cause is known: by its message, and where it was.
fn fix(message: &str, example: &str) -> Option<&'static str> {
    let has = |part: &str| message.contains(part);
    Some(if has("label") && has("does not exist") {
        "A bare @ is a reference: write \\@ for the character, or put the address in backticks."
    } else if (has("unknown variable") || has("unknown math")) && example.contains('$') {
        "In math, letters side by side are one name and there are no LaTeX commands: write a b for a product, frac(a, b), sqrt(x), and quote words (\"loss\")."
    } else if has("unknown variable") {
        "A bare # starts code: write \\# for the character, or put it in backticks."
    } else if has("unclosed delimiter") || has("unclosed") {
        "Something opened wasn't closed: a lone $ starts math (write \\$), and *, _ and [ need their pair (escape them as \\*, \\_, \\[)."
    } else if has("unexpected") && has("closing") {
        "A closing ] or ) with nothing open: escape it (\\]) or check the brackets around it."
    } else if has("expected") {
        "Typst read code or math where you meant text: escape #, $, @ and < with a backslash, or put them in backticks."
    } else {
        return None;
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(mistakes: &mut Mistakes, text: &str, why: &str) -> Vec<Effect> {
        let body = Message::Untypeset { text: text.into(), why: why.into() };
        mistakes.handle(Event::Message { from: Peer::Owner, body }, 0)
    }

    fn lessons(out: &[Effect]) -> Option<String> {
        out.iter().find_map(|e| match e {
            Effect::Send { to: Peer::Owner, body: Message::Context { tag, text, .. } } if tag == "typst-lessons" => Some(text.clone()),
            _ => None,
        })
    }

    #[test]
    fn mistakes_are_kept_by_kind_and_told_the_most_common_first() {
        let mut mistakes = Mistakes::default();
        assert_eq!(lessons(&mistakes.handle(Event::Recalled(None), 0)), None, "nothing known: nothing told");
        failed(&mut mistakes, "costs $5 a month", "unclosed delimiter");
        failed(&mut mistakes, "mail me@example.com", "label `<example.com>` does not exist in the document");
        let out = failed(&mut mistakes, "write to a@b.org", "label `<b.org>` does not exist in the document");
        let told = lessons(&out).expect("told");
        assert!(told.find("does not exist").unwrap() < told.find("unclosed").unwrap(), "{told}");
        assert!(told.contains("(2×)") && told.contains("\\@") && told.contains("a@b.org"), "{told}");
        assert!(out.iter().any(|e| matches!(e, Effect::Remember(_))));
        assert!(out.contains(&context("typst-failed", FAILED, "- label `<b.org>` does not exist in the document: write to a@b.org".into(), false)));
    }

    #[test]
    fn what_was_remembered_is_recalled_in_another_session() {
        let mut first = Mistakes::default();
        let out = failed(&mut first, "$x$ and \\frac{a}{b}", "unknown variable: frac");
        let Some(Effect::Remember(memory)) = out.iter().find(|e| matches!(e, Effect::Remember(_))).cloned() else { panic!() };
        let mut second = Mistakes::default();
        let told = lessons(&second.handle(Event::Recalled(Some(memory)), 0)).expect("told at once");
        assert!(told.contains("frac(a, b)"));
        assert!(fix("unknown variable: …", "`C# and F#`").is_some_and(|fix| fix.contains("\\#")), "outside math, the # hint");
    }

    #[test]
    fn particulars_are_left_out_of_a_kind() {
        assert_eq!(general("label `<b.org>` does not exist"), general("label `<x>` does not exist"));
        assert_eq!(general("expected 3 arguments, found 12"), "expected # arguments, found #");
        assert_eq!(general("unknown variable: frac"), general("unknown variable: mathbb"));
    }
}

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};

use crate::provider::{self, Provider, Turn};
use crate::{Event, Setup};

pub const DEFAULT_MODEL: &str = "claude/haiku";

const INSTRUCTIONS: &str = "You are a secretary taking dictation. You are given the draft so far and what the \
user just said aloud. What they said was transcribed by speech recognition, so words may be misheard: \
read them as the user most likely meant them, given the draft.

What they said may be more of the text, to add where the cursor is (marked ‸ in the draft, or at the end \
if there's no mark); or an instruction to you about the draft (\"scratch that\", \"change Tuesday to \
Wednesday\", \"new paragraph\", \"make that last sentence shorter\", \"start over\"); or both. Tell them \
apart as a good secretary would.

Keep the user's own words: don't add content they didn't ask for, don't answer questions in the text, \
don't summarise. Fix punctuation, capitalisation and obvious mishearings. Where they speak code, paths or \
symbols, write them as code (\"main dot rs\" is main.rs, \"open paren\" is \"(\"). Keep markers like \
[pasted 12 lines] exactly as they are.

Reply with the whole revised draft between <draft> and </draft>, with ‸ where the cursor should now be \
(where more dictation would go), and nothing else.";

struct Secretary {
    model: String,
    provider: Box<dyn Provider>,
}

static SECRETARY: OnceLock<Mutex<Option<Secretary>>> = OnceLock::new();

pub fn model() -> String {
    tau_config::settings().dictation.model.unwrap_or_else(|| DEFAULT_MODEL.to_string())
}

fn cwd() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| "/".into())
}

fn engage(model: &str) -> Result<Secretary, String> {
    let (name, id) = model.split_once('/').ok_or_else(|| format!("dictation model {model}: should be provider/model"))?;
    let provider = provider::registered(&cwd())
        .into_iter()
        .find(|p| p.name() == name)
        .ok_or_else(|| format!("dictation model {model}: no provider {name}"))?;
    Ok(Secretary { model: id.to_string(), provider })
}

pub struct Revised {
    pub text: String,
    pub cursor: usize,
}

pub const CURSOR: char = '‸';

pub fn revise(draft: &str, cursor: usize, said: &str) -> Result<Revised, String> {
    let wanted = model();
    let slot = SECRETARY.get_or_init(|| Mutex::new(None));
    let mut slot = slot.lock().map_err(|_| "the secretary is stuck")?;
    if slot.as_ref().is_none_or(|s| format!("{}/{}", s.provider.name(), s.model) != wanted) {
        *slot = Some(engage(&wanted)?);
    }
    let secretary = slot.as_mut().expect("engaged");
    secretary.provider.clear();

    let cursor = cursor.min(draft.len());
    let marked = if draft.is_empty() { String::new() } else { format!("{}{CURSOR}{}", &draft[..cursor], &draft[cursor..]) };
    let prompt = format!("<draft>\n{marked}\n</draft>\n\n<said>\n{said}\n</said>");

    let mut turn = Turn::new(INSTRUCTIONS, &cwd());
    turn.setup = Setup { instructions: INSTRUCTIONS.into(), tools: Some(vec![]), approve: false };
    let mut reply = String::new();
    let mut failed = None;
    let cancel = AtomicBool::new(false);
    secretary.provider.run(&secretary.model, &prompt, &turn, &cancel, &mut |event| match event {
        Event::Text(text) => reply.push_str(&text),
        Event::Error(e) => failed = Some(e),
        _ => {}
    });
    secretary.provider.clear();
    if reply.trim().is_empty() {
        return Err(failed.unwrap_or_else(|| "the secretary said nothing".into()));
    }
    Ok(parse(&reply))
}

fn parse(reply: &str) -> Revised {
    let inside = match (reply.find("<draft>"), reply.rfind("</draft>")) {
        (Some(a), Some(b)) if a + 7 <= b => &reply[a + 7..b],
        (Some(a), None) => &reply[a + 7..],
        _ => reply,
    };
    let inside = inside.strip_prefix('\n').unwrap_or(inside);
    let inside = inside.strip_suffix('\n').unwrap_or(inside);
    match inside.find(CURSOR) {
        Some(at) => {
            let text = inside.replacen(CURSOR, "", 1).replace(CURSOR, "");
            Revised { cursor: at.min(text.len()), text }
        }
        None => Revised { cursor: inside.len(), text: inside.to_string() },
    }
}

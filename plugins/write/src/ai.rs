//! The AI, as Sezai has it: its prompts (with its writing guide), the agents that answer them
//! (one for each kind of request, so each has its own instructions and model), and reading
//! what comes back.

use tau_protocol::{AgentId, Command, Effect, Heard, Model, Setup};

pub const COMPLETE: AgentId = 1;
pub const EDIT: AgentId = 2;
pub const SUGGEST: AgentId = 3;
pub const REVIEW: AgentId = 4;
pub const ALL: [AgentId; 4] = [COMPLETE, EDIT, SUGGEST, REVIEW];

const TYPST_HINT: &str = "The document is Typst markup, not Markdown: `= Heading`, `== Subheading`, `*bold*`, `_italic_`, `- bullet`, `+ numbered`, `$math$`, `#func(...)`, `// comment`. Never use Markdown syntax (no #, **, or [text](url)).";

/// Sezai's house style for prose, drawn from Gopen & Swan, Mensh & Kording, Williams' _Style_,
/// Knuth's _Mathematical Writing_ and gpt_academic's polishing prompt.
const CLEAR_WRITING: &str = "<writing_guide>
Write for a smart reader who does not know this work.

Sentences
- The character whose story it is goes first, as the subject; the action is the verb (\"we analyzed\", not \"an analysis was performed\").
- Follow the subject with its verb quickly. Don't park a long clause between them.
- Start with familiar information that links back; end with the new or important part, where the stress falls.
- Break up a sentence that makes the reader hold too much. Don't chop one that flows; often moving the key point to the end is the better fix.

Paragraphs and flow
- One message per paragraph: context, then content, then the point it lands on.
- Give context before asking the reader to take in anything new.
- Cover each subject in one place; don't zig-zag. Say parallel things in parallel form.
- Use the same word for the same concept every time. A synonym makes the reader wonder if something changed.

Words
- Plain and precise: use, not utilize; show, not demonstrate the fact that. Keep technical terms where they are exact; define them once.
- Cut filler (very, really, basically), throat-clearing (\"It is important to note that\") and repetition.
- Hedge exactly as much as the evidence warrants, and only once. Keep hedges that carry real uncertainty; cut reflexive ones.
- No AI tells: no \"delve\", \"tapestry\", \"testament\", \"landscape\", \"navigate\", \"pivotal\", \"seamless\", \"robust\" as filler; no \"not just X, but Y\"; no reflexive lists of three; no em-dash pileups; no summarising closers (\"Ultimately, …\").

Math and technical prose
- Don't start a sentence with a symbol. Separate formulas with words. Introduce notation before using it.

Statements and applications
- Say what you did with \"I\"; name the specific result, method or number; show why it leads to what comes next. Evidence over enthusiasm; skip generic passion lines.

Honesty
- Never invent facts, numbers, names or citations, including about the writer's own work and experience: use only what the document says, or leave a short placeholder like ⟨result⟩.
</writing_guide>";

fn instructions(agent: AgentId) -> String {
    match agent {
        COMPLETE => [
            "You are an autocomplete engine. You continue the writer's text at <CURSOR>.",
            "Write clear, plain prose in the writer's voice: the point first, concrete words, active verbs, no filler, no clichés or AI-sounding phrases.",
            "Facts about the writer (projects, places, people, numbers, results) must come from the document. Where you don't know one, put a short placeholder like ⟨result⟩ in its place and keep writing.",
            "The document is Typst: *bold*, _italic_, = headings. Never use Markdown.",
            "Each request says how long to write. Output only the continuation text itself.",
        ]
        .join("\n"),
        EDIT => [
            "You are an inline editing assistant inside a minimalist editor for prose written in Typst.",
            CLEAR_WRITING,
            "Each request asks you either to write new text to insert at <CURSOR>, or to rewrite the text inside <SELECTION>, following the user's instruction.",
            "Output ONLY the replacement text: no preamble, no quotes, no code fences, no explanation.",
            "Preserve surrounding formatting, indentation and voice unless asked otherwise.",
            "Respect the instruction's scope: if it asks for a narrow change (e.g. only fix grammar, translate), change nothing else. Otherwise, write to the guide. Keep the meaning; don't add claims.",
            TYPST_HINT,
            "A follow-up's <SELECTION> holds the result of the writer's earlier instructions (listed in <earlier>). Apply the new instruction to it, keeping what the earlier instructions achieved unless the new one undoes it.",
        ]
        .join("\n"),
        SUGGEST => [
            "You are a careful line editor working through prose written in Typst, one paragraph at a time.",
            CLEAR_WRITING,
            TYPST_HINT,
            "Propose small, concrete edits to the paragraphs in <paragraphs_to_check>: spelling and grammar errors first, then wordy or vague phrasing, passive voice that hides the actor, filler, and inconsistent terms, all judged by the guide.",
            "Read the whole <document> for context (its terminology, its argument, sentences that repeat something said elsewhere), but only propose edits inside <paragraphs_to_check>.",
            "Be sparing: the writer sees every edit as an interruption. Always flag real errors. Propose a style edit only when the phrasing is clearly hard to read, vague or wordy, never for taste or a marginally better word. Don't change meaning, claims, technical terms, citations, Typst markup or ⟨placeholders⟩. At most 2 edits per paragraph, at most 1 of them style; most paragraphs need none.",
            "Return ONLY a JSON array, nothing else: [{\"quote\": string, \"replacement\": string, \"reason\": string, \"kind\": \"grammar\" | \"style\"}].",
            "`kind` is \"grammar\" for spelling, grammar, punctuation, agreement, missing or doubled words and typos; \"style\" for everything else (wordiness, clarity, voice, terms).",
            "`quote` is an exact, verbatim, short substring of one paragraph in <paragraphs_to_check> (a few words up to one sentence) that occurs once. `replacement` is its drop-in replacement. `reason` is 2-6 words, e.g. \"subject-verb agreement\" or \"cut filler\".",
            "If nothing needs changing, return [].",
        ]
        .join("\n"),
        _ => [
            "You are a sharp, kind editor reviewing prose written in Typst.",
            "Return inline comments as a JSON array, nothing else: 3-8 on a whole document, 1-4 on a selected passage.",
            "Each item: {\"quote\": string, \"comment\": string, \"suggestion\"?: string}.",
            "`quote` MUST be an exact, verbatim, short substring of the document (a phrase or one sentence/line) and unique.",
            "`comment` is one concise sentence. `suggestion` (optional) is a drop-in replacement for `quote`.",
            TYPST_HINT,
            "Judge the writing against the guide below: buried points, vague or inflated wording, passive constructions that hide the actor, filler and hedging, unclear logic, and errors. Point at the passages that matter most; skip nitpicks. Suggestions must follow the guide too.",
            "If the writer selected a passage (<selection>), comment only on that passage: every `quote` must come from inside it. Read the rest of the document for context.",
            CLEAR_WRITING,
        ]
        .join("\n"),
    }
}

fn tail(text: &str, most: usize) -> &str {
    let mut from = text.len().saturating_sub(most);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

fn head(text: &str, most: usize) -> &str {
    let mut to = most.min(text.len());
    while !text.is_char_boundary(to) {
        to -= 1;
    }
    &text[..to]
}

/// Asking for a continuation at the cursor: `partial` is the half-typed word before it.
pub fn complete(before: &str, after: &str, long: bool, partial: &str) -> String {
    let length = if long { "Length: one to two paragraphs." } else { "Length: at most one sentence, often less." };
    let word = if partial.is_empty() {
        "If a space is needed before your text, include it.".to_string()
    } else {
        format!(
            "The cursor is in the middle of a word: the writer has typed \"{partial}\" so far. Start your output by writing that whole word from its first letter (beginning exactly with \"{partial}\"), then continue."
        )
    };
    format!(
        "Document type: prose written in Typst\n\n<document>\n{}<CURSOR>{}\n</document>\n\n{length}\n{word}\nOutput only the continuation text itself.",
        tail(before, 6000),
        head(after, 2000)
    )
}

/// Asking for a rewrite of `selected` (or text at the cursor, if it's empty); `earlier` are
/// the instructions before this one and what they made, `original` what was selected first.
pub fn edit(before: &str, selected: &str, after: &str, instruction: &str, earlier: &[(String, String)], original: &str) -> String {
    let (before, after) = (tail(before, 45000), head(after, 15000));
    if selected.is_empty() && earlier.is_empty() {
        return format!("Write new text to insert at <CURSOR>.\n\n<document>\n{before}<CURSOR>{after}\n</document>\n\nInstruction: {instruction}");
    }
    let asked = if earlier.is_empty() {
        format!("Instruction: {instruction}")
    } else {
        let list: Vec<String> = earlier.iter().enumerate().map(|(i, (said, _))| format!("{}. \"{said}\"", i + 1)).collect();
        format!("<earlier>\nOriginal text: {original}\n{}\n</earlier>\n\nNew instruction: {instruction}", list.join("\n"))
    };
    format!("Rewrite the text inside <SELECTION>.\n\n<before>{before}</before>\n<SELECTION>{selected}</SELECTION>\n<after>{after}</after>\n\n{asked}")
}

pub fn suggest(document: &str, paragraphs: &[&str]) -> String {
    format!("<document>\n{}\n</document>\n\n<paragraphs_to_check>\n{}\n</paragraphs_to_check>", head(document, 60000), paragraphs.join("\n\n"))
}

pub fn review(document: &str, selected: Option<&str>) -> String {
    let selected = selected.map(|s| format!("\n\n<selection>\n{s}\n</selection>")).unwrap_or_default();
    format!("<document>\n{}\n</document>{selected}", head(document, 60000))
}

/// The agents, each asked one thing at a time: what's asked while one's answering waits, and
/// what it was answering is dropped.
#[derive(Default)]
pub struct Agents {
    running: [bool; 5],
    waiting: [Option<String>; 5],
    said: [String; 5],
}

/// What an agent said, as far as it's got, or all of it.
pub enum Answer {
    Said(AgentId, String),
    Done(AgentId, String),
    Failed(AgentId, String),
}

impl Agents {
    pub fn create(out: &mut Vec<Effect>) {
        for agent in ALL {
            let setup = Setup { instructions: instructions(agent), tools: Some(vec![]), offered: vec![], approve: false };
            out.push(Effect::Agent(agent, Command::Create(setup)));
        }
    }

    /// `prompt`, asked anew (nothing earlier remembered).
    pub fn ask(&mut self, agent: AgentId, prompt: String, out: &mut Vec<Effect>) {
        let ix = agent as usize;
        if self.running[ix] {
            self.waiting[ix] = Some(prompt);
            out.push(Effect::Agent(agent, Command::Cancel));
        } else {
            self.running[ix] = true;
            self.said[ix].clear();
            out.extend([Effect::Agent(agent, Command::Clear), Effect::Agent(agent, Command::Run(prompt))]);
        }
    }

    pub fn stop(&mut self, agent: AgentId, out: &mut Vec<Effect>) {
        let ix = agent as usize;
        self.waiting[ix] = None;
        if self.running[ix] {
            out.push(Effect::Agent(agent, Command::Cancel));
        }
    }

    pub fn running(&self, agent: AgentId) -> bool {
        self.running[agent as usize]
    }

    /// What `agent` was heard to say: what's to be done with it, if it's still wanted.
    pub fn heard(&mut self, agent: AgentId, heard: Heard, out: &mut Vec<Effect>) -> Option<Answer> {
        let ix = agent as usize;
        if !ALL.contains(&agent) {
            return None;
        }
        let wanted = self.waiting[ix].is_none();
        match heard {
            Heard::Models { models, current } => {
                let family = if agent == COMPLETE { "haiku" } else { "sonnet" };
                if let Some(model) = model_of(family, &models, &current) {
                    out.push(Effect::Agent(agent, Command::SetModel(model)));
                }
                None
            }
            Heard::Text(text) if wanted && self.running[ix] => {
                self.said[ix].push_str(&text);
                Some(Answer::Said(agent, self.said[ix].clone()))
            }
            Heard::Error(why) if wanted && self.running[ix] => Some(Answer::Failed(agent, why)),
            Heard::Done { .. } => {
                self.running[ix] = false;
                let said = std::mem::take(&mut self.said[ix]);
                match self.waiting[ix].take() {
                    Some(prompt) => {
                        self.ask(agent, prompt, out);
                        None
                    }
                    None => Some(Answer::Done(agent, said)),
                }
            }
            _ => None,
        }
    }
}

/// A model of `family`, from the provider in use, as Sezai has them: Haiku for what's
/// suggested as you type (it wants speed), Sonnet for edits, checks and reviews.
fn model_of(family: &str, models: &[Model], current: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.contains(family) || m.name.to_lowercase().contains(family);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}

/// The JSON array in what a model said, if there's one.
pub fn items(said: &str) -> Vec<serde_json::Value> {
    let (Some(start), Some(end)) = (said.find('['), said.rfind(']')) else { return vec![] };
    if end < start {
        return vec![];
    }
    serde_json::from_str::<Vec<serde_json::Value>>(&said[start..=end]).unwrap_or_default()
}

/// What a model wrote, without the code fences it sometimes puts around it, its markers, and
/// characters that don't show; in Typst, a placeholder `<name>` (a label, which would vanish)
/// is `⟨name⟩`.
pub fn cleaned(said: &str, done: bool) -> String {
    let mut text = said.to_string();
    let fenced = text.trim_start().starts_with("```");
    if fenced {
        let start = text.find("```").unwrap_or(0) + 3;
        let rest = &text[start..];
        let line = rest.find('\n').map_or(rest.len(), |i| i + 1);
        text = rest[line..].to_string();
        if let Some(end) = text.rfind("```")
            && (done || text[end..].trim() == "```")
        {
            text.truncate(end);
            text = text.trim_end_matches('\n').to_string();
        }
    }
    text = text.replace("<CURSOR>", "").replace("</CURSOR>", "");
    text.retain(|c| !matches!(c, '\u{00AD}' | '\u{200B}'..='\u{200D}' | '\u{2060}' | '\u{FEFF}'));
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find(['>', '<', '\n']) {
            Some(close) if after[close..].starts_with('>') && close <= 40 => {
                out.push_str(&format!("⟨{}⟩", &after[..close]));
                rest = &after[close + 1..];
            }
            // Unclosed, and more may come: held back.
            None if !done && after.len() <= 40 => return out,
            _ => {
                out.push('<');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The model narrating instead of writing ("Let me output…"): what it wrote isn't shown.
pub fn narrating(said: &str) -> bool {
    let said = said.to_lowercase();
    [
        "let me output",
        "let me try",
        "let me write",
        "let me continue",
        "let me redo",
        "output it properly",
        "output properly",
        "hmm",
        "wait,",
        "the cursor",
        "i'm continuing",
        "i'll complete the",
        "i'll continue the",
    ]
    .iter()
    .any(|tell| said.contains(tell))
}

/// The prose in `text`: runs of lines that aren't blank, code, comments or raw blocks, each
/// at most about 900 bytes. Their ranges.
pub fn prose(text: &str) -> Vec<std::ops::Range<usize>> {
    let (mut blocks, mut raw, mut comment, mut current) = (vec![], false, false, None::<std::ops::Range<usize>>);
    let flush = |current: &mut Option<std::ops::Range<usize>>, blocks: &mut Vec<std::ops::Range<usize>>| {
        if let Some(block) = current.take() {
            let letters = text[block.clone()].split(|c: char| !c.is_alphabetic()).any(|run| run.chars().count() >= 3);
            if letters {
                blocks.push(block);
            }
        }
    };
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let range = at..at + line.trim_end_matches('\n').len();
        at += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            raw = !raw;
            flush(&mut current, &mut blocks);
            continue;
        }
        if comment {
            comment = !trimmed.contains("*/");
            continue;
        }
        if trimmed.starts_with("/*") {
            comment = !trimmed.contains("*/");
            flush(&mut current, &mut blocks);
            continue;
        }
        let code = trimmed.starts_with('#') && trimmed[1..].starts_with(|c: char| c.is_alphabetic());
        if raw || trimmed.is_empty() || trimmed.starts_with("//") || code {
            flush(&mut current, &mut blocks);
            continue;
        }
        if current.as_ref().is_some_and(|block| block.len() > 900) {
            flush(&mut current, &mut blocks);
        }
        current = Some(current.map_or(range.clone(), |block| block.start..range.end));
    }
    flush(&mut current, &mut blocks);
    blocks
}

/// `was` changed to `now`, word by word: what's the same, gone, and new, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Same(String),
    Gone(String),
    New(String),
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut start = 0;
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '\'' || c == '’' {
            0
        } else if c.is_whitespace() {
            1
        } else {
            2
        }
    };
    let mut last = None;
    for (ix, c) in text.char_indices() {
        let k = kind(c);
        if last.is_some_and(|last| last != k || k == 2) {
            out.push(&text[start..ix]);
            start = ix;
        }
        last = Some(k);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

pub fn word_diff(was: &str, now: &str) -> Vec<Part> {
    let (a, b) = (tokens(was), tokens(now));
    if a.len() * b.len() > 400_000 {
        return [Part::Gone(was.into()), Part::New(now.into())].into_iter().filter(|p| !matches!(p, Part::Gone(s) | Part::New(s) if s.is_empty())).collect();
    }
    let mut lcs = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
        }
    }
    let mut parts: Vec<Part> = vec![];
    let mut push = |part: Part| match (parts.last_mut(), part) {
        (Some(Part::Same(s)), Part::Same(t)) | (Some(Part::Gone(s)), Part::Gone(t)) | (Some(Part::New(s)), Part::New(t)) => s.push_str(&t),
        (_, part) => parts.push(part),
    };
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            push(Part::Same(a[i].into()));
            (i, j) = (i + 1, j + 1);
        } else if j < b.len() && (i == a.len() || lcs[i][j + 1] >= lcs[i + 1][j]) {
            push(Part::New(b[j].into()));
            j += 1;
        } else {
            push(Part::Gone(a[i].into()));
            i += 1;
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_comes_back_is_cleaned() {
        assert_eq!(cleaned("```typst\nHello <name>.\n```", true), "Hello ⟨name⟩.");
        assert_eq!(cleaned("so the <res", false), "so the ");
        assert_eq!(cleaned("a < b and 2<3", true), "a < b and 2<3");
        assert!(narrating("Let me output the continuation"));
        assert_eq!(items("Sure: [{\"quote\": \"a\"}] done").len(), 1);
    }

    #[test]
    fn words_are_compared_as_words() {
        let parts = word_diff("the quick fox", "the slow fox jumps");
        assert_eq!(
            parts,
            [Part::Same("the ".into()), Part::New("slow".into()), Part::Gone("quick".into()), Part::Same(" fox".into()), Part::New(" jumps".into())]
        );
    }

    #[test]
    fn prose_is_what_is_written_not_set_up() {
        let text = "#set page(margin: 1cm)\n= Title\n\nA first paragraph\nthat goes on.\n\n```\ncode here\n```\n// a comment\nLast one.";
        let blocks: Vec<&str> = prose(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(blocks, ["= Title", "A first paragraph\nthat goes on.", "Last one."]);
    }
}

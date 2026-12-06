//! The grader: an agent of the tutor's own, on Opus with no tools, that marks what's handed in
//! as a teacher marks a sheet, in red pen: ticks and crosses on passages of it, each with a
//! word, then a verdict, a few lines of feedback and the grade it suggests.

use serde_json::Value;
use tau_protocol::{Agent, AgentId, Cmd, Command, Heard, Model, Setup};

use crate::course::{Card, Concept};
use crate::fsrs::Grade;

pub const GRADER: AgentId = 1;
const FAMILY: &str = "opus";

const GRADING: &str = r#"You mark a learner's handwritten-style work on an exercise in a spaced-repetition course, as a good teacher marks a sheet with a red pen: an explanation, a derivation or an argument, written in Typst.

You're given what was taught (the concept's slide), the exercise, a reference answer, the points a full answer makes, and the source passage it rests on. Judge the work on its own terms:
- A different correct route is as good as the reference's. Don't ask for the reference's wording.
- Check every step of an argument or computation. Mark the first real error precisely: where it is and why it's wrong.
- Reward understanding, not length or vocabulary. A correct claim with no reason, where the exercise asks why, is a gap.
- A recall card (marked <recall/>) asks for one fact from memory: a word, a formula, a short sentence. Mark it right if it says what the reference answer says, in any wording or equivalent notation; partly right if it has the core but misses or garbles part; wrong if it's blank, wrong or a guess around the point. One mark on the answer is enough. Grade it 4 if exact, 3 if right with a trivial slip, 2 if partly right, 1 if wrong.
- Judge the question as written. If it can fairly be read more than one way and the work is right under a reasonable reading, mark it right, and say in a line what the intended reading wanted.
- Expect only what the slide and what came before it teach.
- Be exact and brief. Never invent facts the materials don't support.

Grades:
1 (again): wrong, or the central idea is missing.
2 (hard): the central idea is there, but with a real gap or error.
3 (good): correct and complete in what matters; small slips at most.
4 (easy): correct, complete and precise; nothing to add.

Reply with only a JSON object, nothing else:
{"marks": [{"quote": "…", "ok": true, "note": "…"}], "verdict": "…", "feedback": "…", "grade": 3}
- marks: 1 to 5 of them, in the order of the work: a tick (ok true) on a step that's right and matters, a cross (ok false) on each error or gap. quote is copied exactly from the learner's work, a few words up to a line, found once in it, so it can be underlined there; note is a few words to the learner, as a teacher writes in the margin ("sign flipped", "why?", "yes: the constant drops").
- verdict: one short sentence.
- feedback: at most 80 words, to the learner as "you": what's missing or wrong and why, and, below a 4, the one thing to fix first. Don't restate the reference answer wholesale. Empty if there's nothing to add.
- grade: the number.

Write the notes, verdict and feedback in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x); letters side by side are one name, so write $a b$ for a product. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\."#;

/// What the grader made of the work: its marks, by what they're on, and what it says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub marks: Vec<(String, bool, String)>,
    pub verdict: String,
    pub feedback: String,
    pub grade: Option<Grade>,
}

/// The grader, asked one thing at a time: what's asked while it answers waits, and what it was
/// answering is dropped.
#[derive(Default)]
pub struct Grader {
    running: bool,
    waiting: Option<String>,
    said: String,
}

pub enum Reply {
    Done(String),
    Failed(String),
}

impl Grader {
    pub fn declared() -> Agent {
        Agent { id: GRADER, setup: Setup { instructions: GRADING.into(), tools: Some(vec![]), approve: false } }
    }

    pub fn ask(&mut self, prompt: String, out: &mut Vec<Cmd>) {
        if self.running {
            self.waiting = Some(prompt);
            out.push(Cmd::Agent(GRADER, Command::Cancel));
            return;
        }
        (self.running, self.said) = (true, String::new());
        out.extend([Cmd::Agent(GRADER, Command::Clear), Cmd::Agent(GRADER, Command::Run(prompt))]);
    }

    pub fn stop(&mut self, out: &mut Vec<Cmd>) {
        self.waiting = None;
        if self.running {
            out.push(Cmd::Agent(GRADER, Command::Cancel));
        }
    }

    pub fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) -> Option<Reply> {
        let wanted = self.waiting.is_none() && self.running;
        match heard {
            Heard::Models { models, current } => {
                if let Some(model) = model_of(&models, &current) {
                    out.push(Cmd::Agent(GRADER, Command::SetModel(model)));
                }
                None
            }
            Heard::Text(text) if wanted => {
                self.said.push_str(&text);
                None
            }
            Heard::Error(why) if wanted => Some(Reply::Failed(why)),
            Heard::Done { .. } => {
                self.running = false;
                let said = std::mem::take(&mut self.said);
                match self.waiting.take() {
                    Some(prompt) => {
                        self.ask(prompt, out);
                        None
                    }
                    None => Some(Reply::Done(said)),
                }
            }
            _ => None,
        }
    }
}

fn model_of(models: &[Model], current: &str) -> Option<String> {
    let provider = current.split('/').next().unwrap_or_default();
    let of = |m: &&Model| m.id.contains(FAMILY) || m.name.to_lowercase().contains(FAMILY);
    let model = models.iter().filter(of).find(|m| m.provider == provider).or_else(|| models.iter().find(of))?;
    Some(model.full()).filter(|full| full != current)
}

/// What the grader's asked: the lesson, the exercise and its answer, and the work, with how
/// many of the steps were peeked at.
pub fn prompt(concept: &Concept, card: &Card, work: &str, peeked: usize) -> String {
    let mut said = format!("<concept title=\"{}\">\n{}\n</concept>\n\n<exercise>\n{}\n</exercise>\n\n", concept.title, concept.slide.trim(), card.q.trim());
    if card.kind == crate::course::Kind::Recall {
        said.push_str("<recall/>\n\n");
    }
    if !card.steps.is_empty() {
        let steps: Vec<String> = card.steps.iter().enumerate().map(|(at, step)| format!("{}. {}", at + 1, step.trim())).collect();
        said.push_str(&format!("<reference_steps>\n{}\n</reference_steps>\n\n", steps.join("\n")));
    }
    if !card.a.trim().is_empty() {
        said.push_str(&format!("<reference_answer>\n{}\n</reference_answer>\n\n", card.a.trim()));
    }
    if !card.points.is_empty() {
        let points: Vec<String> = card.points.iter().map(|point| format!("- {}", point.trim())).collect();
        said.push_str(&format!("<points>\n{}\n</points>\n\n", points.join("\n")));
    }
    if let Some(cite) = card.cite.as_ref().filter(|cite| !cite.quote.trim().is_empty()) {
        said.push_str(&format!("<source_passage>\n{}\n</source_passage>\n\n", cite.quote.trim()));
    }
    if peeked > 0 {
        said.push_str(&format!("The learner peeked at {peeked} of the {} reference steps while working: weigh the grade by what they did themselves.\n\n", card.steps.len()));
    }
    said.push_str(&format!("<learner_work>\n{}\n</learner_work>", work.trim()));
    said
}

/// The grader's answer, read: the JSON object in it, if there's one.
pub fn read(said: &str) -> Option<Verdict> {
    let (start, end) = (said.find('{')?, said.rfind('}')?);
    let value: Value = serde_json::from_str(said.get(start..=end)?).ok()?;
    let marks = value["marks"]
        .as_array()
        .map(|marks| {
            marks
                .iter()
                .filter_map(|mark| Some((mark["quote"].as_str()?.to_string(), mark["ok"].as_bool().unwrap_or(false), mark["note"].as_str().unwrap_or_default().to_string())))
                .collect()
        })
        .unwrap_or_default();
    let grade = value["grade"].as_u64().or_else(|| value["grade"].as_str()?.trim().parse().ok()).and_then(|grade| Grade::from_number(grade as u8));
    let text = |key: &str| value[key].as_str().unwrap_or_default().trim().to_string();
    Some(Verdict { marks, verdict: text("verdict"), feedback: text("feedback"), grade })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_and_a_grade_are_read_from_what_it_says() {
        let said = "Here:\n{\"marks\": [{\"quote\": \"a - y\", \"ok\": true, \"note\": \"yes\"}, {\"quote\": \"W x\", \"ok\": false, \"note\": \"$W^T$\"}], \"verdict\": \"Nearly.\", \"feedback\": \"\", \"grade\": 2}";
        let verdict = read(said).unwrap();
        assert_eq!(verdict.marks, [("a - y".to_string(), true, "yes".to_string()), ("W x".to_string(), false, "$W^T$".to_string())]);
        assert_eq!((verdict.verdict.as_str(), verdict.grade), ("Nearly.", Some(Grade::Hard)));
        assert_eq!(read("{\"verdict\": \"Right.\", \"grade\": \"4\"}").unwrap().grade, Some(Grade::Easy));
        assert!(read("no json").is_none());
    }

    #[test]
    fn what_is_asked_while_it_answers_waits_and_what_it_was_answering_is_dropped() {
        let mut grader = Grader::default();
        let mut out = vec![];
        grader.ask("one".into(), &mut out);
        assert_eq!(out, [Cmd::Agent(GRADER, Command::Clear), Cmd::Agent(GRADER, Command::Run("one".into()))]);
        out.clear();
        grader.ask("two".into(), &mut out);
        assert_eq!(out, [Cmd::Agent(GRADER, Command::Cancel)]);
        grader.heard(Heard::Text("old".into()), &mut out);
        out.clear();
        assert!(grader.heard(Heard::Done { left: vec![] }, &mut out).is_none());
        assert_eq!(out.last(), Some(&Cmd::Agent(GRADER, Command::Run("two".into()))));
        grader.heard(Heard::Text("new".into()), &mut out);
        assert!(matches!(grader.heard(Heard::Done { left: vec![] }, &mut out), Some(Reply::Done(said)) if said == "new"));
    }
}

use tau_protocol::{AgentId, Command, Effect, Heard, Model, Setup};

use crate::course::{Card, Concept};
use crate::fsrs::Grade;

pub const GRADER: AgentId = 1;
pub const VARIER: AgentId = 2;
const FAMILY: &str = "opus";

pub const GRADING: &str = "You grade a learner's written answer to an exercise in a spaced-repetition course: an explanation, a derivation or an argument.

You're given what was taught (the concept's slide), the exercise, a reference answer, the points a full answer makes, and the source passage it rests on. Judge the learner's answer on its own terms:
- A different correct route is as good as the reference's. Don't ask for the reference's wording.
- Check every step of an argument or computation. Name the first real error precisely: where it is and why it's wrong.
- Reward understanding, not length or vocabulary. A correct claim with no reason, where the exercise asks why, is a gap.
- Judge the question as written. If it can fairly be read more than one way, and the learner's answer is right under a reasonable reading (especially one the slide invites), grade it as right for that reading, and say in a line what the intended reading wanted, as a note rather than a fault.
- Expect only what the slide and what came before it teach. What the exercise needs but the slide doesn't teach isn't the learner's gap: grade what they could know, and say what was missing from the lesson.
- Be exact and brief. Never invent facts the materials don't support.

Grades:
1 (again): wrong, or the central idea is missing.
2 (hard): the central idea is there, but with a real gap or error.
3 (good): correct and complete in what matters; small slips at most.
4 (easy): correct, complete and precise; nothing to add.

Reply in exactly this form:
VERDICT: one short sentence.
Then the feedback, at most 120 words, to the learner as \"you\": what's right, what's missing or wrong and why, and, below a 4, the one thing to fix first. Don't restate the reference answer wholesale.
GRADE: the number, alone on the last line.

Write the verdict and feedback in Typst markup, not Markdown or LaTeX: *bold*, _italic_, - bullets; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x), sum_(i=1)^n; letters side by side are one name, so write $a b$ for a product and quote words in math: $x_\"max\"$. Escape a literal $, #, @, * or _ with a backslash.";

pub const VARYING: &str = "You write exercises for a spaced-repetition course: each time an exercise comes up for review, a new version of it, so the learner practises the idea rather than memorizing one answer.

You're given what was taught (the concept's slide), the exercise as it was first written (its question, steps, model answer and the points a full answer makes), the source passage it rests on, and the versions asked before. Write one new version that tests the same idea at the same difficulty:
- Change the setting, not the idea: another SDE or distribution, other numbers, the converse, a special case, a consequence, or a derivation instead of an explanation (or the other way round).
- It must be answerable from what the slide teaches and standard mathematics, in a few sentences or a short derivation.
- Don't repeat a version asked before, and don't reuse the original's wording.
- The question makes sense alone: it never refers to the slide, the course or a source.
- Be correct. Check the model answer and every step yourself; a wrong reference teaches the wrong thing.

Reply with only a JSON object, nothing else:
{\"q\": the question, \"steps\": [the solution's steps, 2 to 5, each one move; [] for an explanation], \"a\": the model answer, as a good student would write it, \"points\": [2 to 4 things a full answer must make, each one checkable]}

Write each string in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x), sum_(i=1)^n, cal(N)(mu, sigma^2 I); letters side by side are one name, so write $a b$ for a product and quote words in math: $x_\"max\"$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\\\.";

#[derive(Debug, Default)]
pub struct Asker<const ID: AgentId> {
    running: bool,
    waiting: Option<(String, bool)>,
    pub said: String,
    pub unavailable: Option<String>,
}

pub enum Reply {
    Said(String),
    Done(String),
    Failed(String),
}

impl<const ID: AgentId> Asker<ID> {
    pub fn create(instructions: &str, out: &mut Vec<Effect>) {
        let setup = Setup { instructions: instructions.into(), tools: Some(vec![]), offered: vec![], approve: false };
        out.push(Effect::Agent(ID, Command::Create(setup)));
    }

    pub fn running(&self) -> bool {
        self.running
    }

    pub fn ask(&mut self, prompt: String, fresh: bool, out: &mut Vec<Effect>) {
        if self.running {
            self.waiting = Some((prompt, fresh));
            out.push(Effect::Agent(ID, Command::Cancel));
            return;
        }
        self.running = true;
        self.said.clear();
        if fresh {
            out.push(Effect::Agent(ID, Command::Clear));
        }
        out.push(Effect::Agent(ID, Command::Run(prompt)));
    }

    pub fn stop(&mut self, out: &mut Vec<Effect>) {
        self.waiting = None;
        if self.running {
            out.push(Effect::Agent(ID, Command::Cancel));
        }
    }

    pub fn heard(&mut self, heard: Heard, out: &mut Vec<Effect>) -> Option<Reply> {
        let wanted = self.waiting.is_none();
        match heard {
            Heard::Models { models, current } => {
                if let Some(model) = model_of(&models, &current) {
                    out.push(Effect::Agent(ID, Command::SetModel(model)));
                }
                None
            }
            Heard::Error(why) if !self.running => {
                self.unavailable = Some(why);
                None
            }
            Heard::Text(text) if wanted => {
                self.said.push_str(&text);
                Some(Reply::Said(self.said.clone()))
            }
            Heard::Error(why) if wanted => Some(Reply::Failed(why)),
            Heard::Done { .. } => {
                self.running = false;
                let said = std::mem::take(&mut self.said);
                match self.waiting.take() {
                    Some((prompt, fresh)) => {
                        self.ask(prompt, fresh, out);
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

pub fn prompt(concept: &Concept, card: &Card, quote: Option<&str>, answer: &str, hints: usize) -> String {
    let mut said = format!("<concept title=\"{}\">\n{}\n</concept>\n\n<exercise>\n{}\n</exercise>\n\n", concept.title, concept.slide.trim(), card.q.trim());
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
    if let Some(quote) = quote.filter(|quote| !quote.trim().is_empty()) {
        said.push_str(&format!("<source_passage>\n{}\n</source_passage>\n\n", quote.trim()));
    }
    if hints > 0 {
        said.push_str(&format!("The learner looked at {hints} of the {} reference steps before answering: weigh the grade by what they did themselves.\n\n", card.steps.len()));
    }
    said.push_str(&format!("<learner_answer>\n{}\n</learner_answer>", answer.trim()));
    said
}

pub fn vary(concept: &Concept, card: &Card, quote: Option<&str>, before: &[String]) -> String {
    let mut said = format!("<concept title=\"{}\">\n{}\n</concept>\n\n<exercise>\n{}\n</exercise>\n\n", concept.title, concept.slide.trim(), card.q.trim());
    if !card.steps.is_empty() {
        let steps: Vec<String> = card.steps.iter().enumerate().map(|(at, step)| format!("{}. {}", at + 1, step.trim())).collect();
        said.push_str(&format!("<steps>\n{}\n</steps>\n\n", steps.join("\n")));
    }
    said.push_str(&format!("<model_answer>\n{}\n</model_answer>\n\n", card.a.trim()));
    if !card.points.is_empty() {
        let points: Vec<String> = card.points.iter().map(|point| format!("- {}", point.trim())).collect();
        said.push_str(&format!("<points>\n{}\n</points>\n\n", points.join("\n")));
    }
    if let Some(quote) = quote.filter(|quote| !quote.trim().is_empty()) {
        said.push_str(&format!("<source_passage>\n{}\n</source_passage>\n\n", quote.trim()));
    }
    if !before.is_empty() {
        let before: Vec<String> = before.iter().map(|q| format!("- {}", q.trim())).collect();
        said.push_str(&format!("<asked_before>\n{}\n</asked_before>\n\n", before.join("\n")));
    }
    said.push_str("Write the new version.");
    said
}

#[derive(serde::Deserialize)]
struct Varied {
    q: String,
    #[serde(default)]
    steps: Vec<String>,
    a: String,
    #[serde(default)]
    points: Vec<String>,
}

pub fn varied(card: &Card, said: &str) -> Option<Card> {
    let (start, end) = (said.find('{')?, said.rfind('}')?);
    let varied: Varied = serde_json::from_str(said.get(start..=end)?).ok()?;
    if varied.q.trim().is_empty() || (varied.a.trim().is_empty() && varied.points.is_empty()) {
        return None;
    }
    Some(Card { q: varied.q, steps: varied.steps, a: varied.a, points: varied.points, ..card.clone() })
}

pub fn revised(answer: &str) -> String {
    format!("The learner revised their answer:\n\n<learner_answer>\n{}\n</learner_answer>\n\nGrade the revision, in the same form; say what the revision fixed, if anything.", answer.trim())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub verdict: String,
    pub feedback: String,
    pub grade: Option<Grade>,
}

pub fn read(said: &str) -> Verdict {
    let mut verdict = Verdict::default();
    let mut feedback = vec![];
    for line in said.lines() {
        let trimmed = line.trim().trim_matches('*').trim();
        if let Some(rest) = trimmed.strip_prefix("VERDICT:") {
            verdict.verdict = rest.trim().to_string();
        } else if let Some(rest) = trimmed.strip_prefix("GRADE:") {
            verdict.grade = rest.trim().chars().find(char::is_ascii_digit).and_then(|digit| Grade::from_number(digit as u8 - b'0'));
        } else {
            feedback.push(line);
        }
    }
    verdict.feedback = feedback.join("\n").trim().to_string();
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_is_read_as_it_streams_and_when_done() {
        let said = "VERDICT: Right idea, one gap.\nYou say $Z$ drops out but not *why*.\n\nGRADE: 2";
        let read = read(said);
        assert_eq!(read.verdict, "Right idea, one gap.");
        assert_eq!(read.feedback, "You say $Z$ drops out but not *why*.");
        assert_eq!(read.grade, Some(Grade::Hard));
        let partial = super::read("VERDICT: Corr");
        assert_eq!((partial.verdict.as_str(), partial.grade), ("Corr", None));
        assert_eq!(super::read("**GRADE: 4**").grade, Some(Grade::Easy));
    }

    #[test]
    fn what_is_asked_while_it_answers_waits_and_what_it_was_answering_is_dropped() {
        let mut grader = Asker::<GRADER>::default();
        let mut out = vec![];
        grader.ask("one".into(), true, &mut out);
        assert_eq!(out, [Effect::Agent(GRADER, Command::Clear), Effect::Agent(GRADER, Command::Run("one".into()))]);
        out.clear();
        grader.ask("two".into(), false, &mut out);
        assert_eq!(out, [Effect::Agent(GRADER, Command::Cancel)]);
        assert!(grader.heard(Heard::Text("old".into()), &mut out).is_none());
        out.clear();
        assert!(grader.heard(Heard::Done { left: vec![] }, &mut out).is_none());
        assert_eq!(out, [Effect::Agent(GRADER, Command::Run("two".into()))]);
        assert!(matches!(grader.heard(Heard::Text("new".into()), &mut out), Some(Reply::Said(s)) if s == "new"));
        assert!(matches!(grader.heard(Heard::Done { left: vec![] }, &mut out), Some(Reply::Done(s)) if s == "new"));
    }

    #[test]
    fn a_new_version_keeps_the_card_and_its_source_and_changes_what_is_asked() {
        let card = Card { id: "w".into(), kind: crate::course::Kind::Write, q: "Why?".into(), a: "Because.".into(), ..Card::default() };
        let said = "Here it is:\n{\"q\": \"Why not?\", \"steps\": [], \"a\": \"Since $x$.\", \"points\": [\"names $x$\"]}";
        let new = varied(&card, said).unwrap();
        assert_eq!((new.id.as_str(), new.kind, new.q.as_str(), new.points.len()), ("w", crate::course::Kind::Write, "Why not?", 1));
        assert!(varied(&card, "{\"q\": \"\", \"a\": \"x\"}").is_none(), "nothing asked");
        assert!(varied(&card, "no json").is_none());
    }

    #[test]
    fn without_models_it_says_so() {
        let mut grader = Asker::<GRADER>::default();
        grader.heard(Heard::Error("It hasn't been given your models.".into()), &mut vec![]);
        assert!(grader.unavailable.is_some());
    }
}

//! The grader: an agent of the tutor's own, on Opus with no tools, that marks what's handed in
//! as a teacher marks a sheet, in red pen: ticks and crosses on passages of it, each with a
//! word, then a verdict, a few lines of feedback and the grade it suggests.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tau_protocol::{Agent, AgentId, Cmd, Command, Heard, Model, Setup};

use crate::course::{Card, Concept, Review};

pub const GRADER: AgentId = 1;
const FAMILY: &str = "opus";

const GRADING: &str = r#"You mark a learner's handwritten-style work on an exercise in a spaced-repetition course, as a good teacher marks a sheet with a red pen: an explanation, a derivation or an argument, written in Typst.

You're given what was taught (the concept's slide), the exercise, a reference answer, the points a full answer makes, and the source passage it rests on. Judge the work on its own terms:
- The rule above all: is the work a correct answer to the question as it's stated? If it can be read so, it's right, whatever the reference says. The reference is one correct answer, not the only one: a different notation or convention (a normalizing constant written $Z$ or as $1\/K$, $P(x) = f(x)\/Z$ or $P(x) = K f(x)$), an equivalent form, another correct route or other correct wording is as good as the reference's, and is never marked down for differing from it. Only what the question itself asks for can be missing.
- The points are the substance a full answer makes, not its wording or symbols: a point is made if the work makes it in any equivalent form.
- Check every step of an argument or computation. Mark the first real error precisely: where it is and why it's wrong.
- Reward understanding, not length or vocabulary. A correct claim with no reason, where the exercise asks why, is a gap.
- A recall card (marked <recall/>) asks for one fact from memory: a word, a formula, a short sentence. Mark it right if it's a correct answer to the question as asked, in any wording, notation or convention; partly right if it has the core but misses or garbles part; wrong if it's blank, wrong or a guess around the point. One mark on the answer is enough. Score it about 95 if exact, 80 if right with a trivial slip, 55 to 65 if partly right, under 50 if wrong.
- Judge the question as written. If it can fairly be read more than one way and the work is right under a reasonable reading, mark it right, and say in a line what the intended reading wanted.
- Expect only what the slide and what came before it teach.
- An exact answer is complete: $9 e^(-2)$, $27\/16$, $2 Phi(1) - 1$. Never ask for a decimal value or mark the work down for leaving one out, even where the question or the reference has one; arithmetic is not what's being learned.
- Be exact and brief. Never invent facts the materials don't support.

The concept builds on others the learner has met before, listed in <prerequisites> (each with its id, its question and answer), if any. Say which of them the work actually used, and how well that use shows the prerequisite is known: only those it really put to work (applied a definition, used the result, carried out the method), not those it only names, and none the work didn't need to touch. A use that's correct scores high; one that misapplies it, states it wrongly or confuses it with something else scores low, even if the rest of the work is fine. Most work uses none or one or two.

The score, out of 100, is how well the work shows the idea is known; it schedules when the concept comes back, so use the whole range:
- under 50: not known. Blank, wrong, a guess around the point, or the central idea missing (0 nothing of use, 25 the wrong idea, 40 fragments of the right one).
- 50 to 74: the central idea is there, with a real gap or error (50 barely, 65 one clear gap).
- 75 to 89: correct and complete in what matters; small slips at most.
- 90 to 100: correct, complete and precise; nothing to add.

Reply with only a JSON object, nothing else:
{"marks": [{"quote": "…", "ok": true, "note": "…"}], "verdict": "…", "feedback": "…", "score": 80, "uses": [{"id": "…", "score": 90}]}
- marks: 1 to 5 of them, in the order of the work: a tick (ok true) on a step that's right and matters, a cross (ok false) on each error or gap. quote is copied exactly from the learner's work, a few words up to a line, found once in it, so it can be underlined there; note is a few words to the learner, as a teacher writes in the margin ("sign flipped", "why?", "yes: the constant drops").
- verdict: one short sentence.
- feedback: at most 80 words, to the learner as "you": what's missing or wrong and why, and, below 90, the one thing to fix first. Don't restate the reference answer wholesale. Empty if there's nothing to add.
- score: the number, 0 to 100.
- uses: the prerequisites used, each by its id as given and scored 0 to 100 on the same scale; [] if none.

Write the notes, verdict and feedback in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x); letters side by side are one name, so write $a b$ for a product. A sub- or superscript that's a letter, name or string takes a ( right after it into the script: $f_i(x)$ sets (x) small beside the i, so leave a space before the arguments: $f_i (x)$, $Z_mu (u)$, $x_"max" (t)$; a number or a script in parentheses needs none: $f_1(x)$, $L^(-1)(u, v)$. A prime goes before the subscript, $f'_e (t)$, since $f_e'$ primes the e. A script of more than one symbol goes in parentheses: $p_(u v)$, $e^(-beta t)$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\."#;

/// What the grader made of the work: its marks, by what they're on, and what it says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub marks: Vec<(String, bool, String)>,
    pub verdict: String,
    pub feedback: String,
    pub score: Option<f64>,
    /// The prerequisites the work used, by the ids they were given by, each with how well.
    #[serde(default)]
    pub uses: Vec<(String, f64)>,
}

/// An answer handed in, waiting to be marked: whose it is, the question it answers, what was
/// written and when, and what the grader's asked. For the writer, a concept to write a question
/// for (`key` its id).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub folder: String,
    pub key: String,
    #[serde(default)]
    pub card: Option<Card>,
    pub answer: String,
    pub at: i64,
    pub prompt: String,
    /// The prerequisites the grader's told of, as (course folder, concept id), in the order of
    /// the ids it's given: `p1`, `p2`, ….
    #[serde(default)]
    pub needs: Vec<(String, String)>,
}

/// An agent of the tutor's, the grader or the writer, given its jobs in turn in the background
/// while the user goes on.
pub struct Grader {
    id: AgentId,
    jobs: VecDeque<Job>,
    running: bool,
    said: String,
    error: Option<String>,
}

pub enum Reply {
    Done(String),
    Failed(String),
}

impl Default for Grader {
    fn default() -> Self {
        Grader::new(GRADER)
    }
}

impl Grader {
    pub fn new(id: AgentId) -> Self {
        Grader { id, jobs: VecDeque::new(), running: false, said: String::new(), error: None }
    }

    pub fn declared() -> Agent {
        Agent { id: GRADER, setup: Setup { instructions: GRADING.into(), tools: Some(vec![]), approve: false } }
    }

    /// What's waiting to be marked, the one being marked first.
    pub fn jobs(&self) -> &VecDeque<Job> {
        &self.jobs
    }

    /// Put in line: marked once those before it are.
    pub fn ask(&mut self, job: Job, out: &mut Vec<Cmd>) {
        self.jobs.push_back(job);
        self.resume(out);
    }

    /// The jobs left from before, put back in line, not yet started.
    pub fn restore(&mut self, jobs: Vec<Job>) {
        self.jobs.extend(jobs);
    }

    /// The next in line started, if nothing's being marked.
    pub fn resume(&mut self, out: &mut Vec<Cmd>) {
        let Some(job) = self.jobs.front().filter(|_| !self.running) else { return };
        (self.running, self.said, self.error) = (true, String::new(), None);
        out.extend([Cmd::Agent(self.id, Command::Clear), Cmd::Agent(self.id, Command::Run(job.prompt.clone()))]);
    }

    /// What the grader said: once it's done, the job it was marking and its answer.
    pub fn heard(&mut self, heard: Heard, out: &mut Vec<Cmd>) -> Option<(Job, Reply)> {
        match heard {
            Heard::Models { models, current } => {
                if let Some(model) = model_of(&models, &current) {
                    out.push(Cmd::Agent(self.id, Command::SetModel(model)));
                }
                None
            }
            Heard::Text(text) if self.running => {
                self.said.push_str(&text);
                None
            }
            Heard::Error(why) if self.running => {
                self.error = Some(why);
                None
            }
            Heard::Done { .. } if self.running => {
                self.running = false;
                let job = self.jobs.pop_front()?;
                let reply = match self.error.take() {
                    Some(why) => Reply::Failed(why),
                    None => Reply::Done(std::mem::take(&mut self.said)),
                };
                self.resume(out);
                Some((job, reply))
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

/// What the grader's asked: the lesson, the exercise and its answer, the concepts it builds on,
/// and the work.
pub fn prompt(concept: &Concept, card: &Card, needs: &[&Concept], work: &str) -> String {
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
    if !needs.is_empty() {
        said.push_str("<prerequisites>\n");
        for (at, need) in needs.iter().enumerate() {
            let Some(card) = need.cards.first() else { continue };
            said.push_str(&format!("<prerequisite id=\"p{}\" title=\"{}\">\nQ: {}\nA: {}\n</prerequisite>\n", at + 1, need.title, card.q.trim(), card.a.trim()));
        }
        said.push_str("</prerequisites>\n\n");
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
    let number = |key: &str| value[key].as_f64().or_else(|| value[key].as_str()?.trim().parse().ok());
    let score = number("score").or_else(|| Some(Review { card: String::new(), at: 0, grade: number("grade")? as u8, score: None, via: None }.score())).map(|score| score.clamp(0.0, 100.0));
    let text = |key: &str| value[key].as_str().unwrap_or_default().trim().to_string();
    let uses = value["uses"]
        .as_array()
        .map(|uses| {
            uses.iter()
                .filter_map(|used| {
                    let score = used["score"].as_f64().or_else(|| used["score"].as_str()?.trim().parse().ok())?;
                    Some((used["id"].as_str()?.trim().to_string(), score.clamp(0.0, 100.0)))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Verdict { marks, verdict: text("verdict"), feedback: text("feedback"), score, uses })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_and_a_score_are_read_from_what_it_says() {
        let said = "Here:\n{\"marks\": [{\"quote\": \"a - y\", \"ok\": true, \"note\": \"yes\"}, {\"quote\": \"W x\", \"ok\": false, \"note\": \"$W^T$\"}], \"verdict\": \"Nearly.\", \"feedback\": \"\", \"score\": 62}";
        let verdict = read(said).unwrap();
        assert_eq!(verdict.marks, [("a - y".to_string(), true, "yes".to_string()), ("W x".to_string(), false, "$W^T$".to_string())]);
        assert_eq!((verdict.verdict.as_str(), verdict.score), ("Nearly.", Some(62.0)));
        assert_eq!(read("{\"verdict\": \"Right.\", \"score\": \"140\"}").unwrap().score, Some(100.0));
        assert_eq!(read("{\"verdict\": \"Right.\", \"grade\": 3}").unwrap().score, Some(80.0), "a grade, from an older grader");
        assert!(read("no json").is_none());
        let used = read(r#"{"verdict": "Right.", "score": 90, "uses": [{"id": "p2", "score": 85}, {"id": "p1", "score": "30"}, {"score": 50}]}"#).unwrap();
        assert_eq!(used.uses, [("p2".to_string(), 85.0), ("p1".to_string(), 30.0)]);
    }

    fn job(answer: &str) -> Job {
        Job { folder: "f".into(), key: "c/k".into(), card: None, answer: answer.into(), at: 0, prompt: format!("mark {answer}"), needs: vec![] }
    }

    #[test]
    fn what_is_handed_in_is_marked_in_turn_and_nothing_is_dropped() {
        let mut grader = Grader::default();
        let mut out = vec![];
        grader.ask(job("one"), &mut out);
        assert_eq!(out, [Cmd::Agent(GRADER, Command::Clear), Cmd::Agent(GRADER, Command::Run("mark one".into()))]);
        out.clear();
        grader.ask(job("two"), &mut out);
        assert!(out.is_empty(), "it waits its turn");
        grader.heard(Heard::Text("first".into()), &mut out);
        let (done, reply) = grader.heard(Heard::Done { left: vec![] }, &mut out).unwrap();
        assert!(done.answer == "one" && matches!(reply, Reply::Done(said) if said == "first"));
        assert_eq!(out.last(), Some(&Cmd::Agent(GRADER, Command::Run("mark two".into()))), "the next one started");
        grader.heard(Heard::Error("overloaded".into()), &mut out);
        let (done, reply) = grader.heard(Heard::Done { left: vec![] }, &mut out).unwrap();
        assert!(done.answer == "two" && matches!(reply, Reply::Failed(why) if why == "overloaded"));
        assert!(grader.jobs().is_empty());
    }
}

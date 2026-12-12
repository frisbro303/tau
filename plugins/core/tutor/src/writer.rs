//! The writer: an agent of the tutor's own, on Opus with no tools, that writes the question a
//! concept is asked next time it's due, as soon as its last answer is marked, so it's ready.
//! It may vary the question, to keep the idea from being remembered as one answer, but it
//! makes it altogether different only where the concept has another side worth asking.

use serde_json::Value;
use tau_protocol::{Agent, AgentId, Setup};

use crate::course::{Attempt, Card, Concept, Kind};

pub const WRITER: AgentId = 2;

const WRITING: &str = r#"You write the next review question for one concept in a spaced-repetition course. The learner met the concept on a slide and answered its first question; it comes back for review at growing intervals, and each time it's asked by the question you write now.

You're given the slide, the concept, its question as first written (with its steps, model answer and points), the source passage it rests on, the concepts it builds on that the learner has already learnt (its prerequisites, each with its question and answer), and the questions asked before with how the answers went; for the latest, also what the learner wrote and what the grader said of it.

Decide how much to change it:
- The aim is that the learner knows the idea, not one answer to one question. Varying a question (another case, other numbers, another function or distribution, the converse, a special case) keeps it from being remembered as a string. Condition on what was asked before: don't ask the same variant twice in a row if there's a natural other one.
- Make it a different kind of question (another angle: a why instead of a how, a non-example, a consequence) only if the concept really has that other side and it is worth knowing. Many concepts don't: a definition or a fact may be best asked the same way, or nearly. Then keep it close, or the same. Never force novelty, and never drift to a neighbouring concept.
- After a weak answer, aim at what the grader found missing or wrong: the step skipped, the condition forgotten, the idea it was confused with. Ask it so that exactly that has to be got right this time, without saying what it was. After strong ones, a harder variant is fine, at most a step harder.
- Keep its kind: a recall card stays a short recall, a problem stays a problem, an explanation stays an explanation.
- It must be solvable from what the course corpus has taught the learner, and nothing else: the slide and the prerequisites given. Every definition, result, method and piece of notation the question or its answer uses is one of these teaches; if a variant would need anything else, however standard, don't ask that variant. It's solvable in a few lines. One question, one task: no "and explain why". It makes sense alone: never refer to the slide, the course, concepts, a source or earlier questions.
- Ask for exact answers: a closed form, a fraction, an expression in $e$, $pi$ or $Phi$. Never ask for a decimal value or a numerical approximation, nor put one in the answer or the points; arithmetic is not what's being learned. Choose numbers that make a comparison exact where one is needed ($u = e^(-1)$ against $alpha = e^(-3\/2)$, not $u = 0.3$).
- Be correct. Work the answer and every step yourself; a wrong reference teaches the wrong thing.

Reply with only a JSON object, nothing else:
{"q": "…", "steps": ["…"], "a": "…", "points": ["…"]}
- q: the question. a: the model answer, as a good student would write it; for a recall question, the full expected answer and what else counts as right.
- steps: for a problem, 2 to 5 hints, each one move; otherwise [].
- points: for a problem or an explanation, 2 to 4 things a full answer must make, each checkable; for a recall question, [].

Write each string in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x), sum_(i=1)^n; letters side by side are one name, so write $a b$ for a product, and quote words in math: $x_"max"$. A sub- or superscript that's a letter, name or string takes a ( right after it into the script: $f_i(x)$ sets (x) small beside the i, so leave a space before the arguments: $f_i (x)$, $Z_mu (u)$, $x_"max" (t)$; a number or a script in parentheses needs none: $f_1(x)$, $L^(-1)(u, v)$. A prime goes before the subscript, $f'_e (t)$, since $f_e'$ primes the e. A script of more than one symbol goes in parentheses: $p_(u v)$, $e^(-beta t)$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\."#;

pub fn declared() -> Agent {
    Agent { id: WRITER, setup: Setup { instructions: WRITING.into(), tools: Some(vec![]), approve: false } }
}

/// What the writer's asked: the lesson, the question as written, the concepts it builds on that
/// have been learnt, and the questions asked since, the latest last, with how they went.
pub fn prompt(concept: &Concept, needs: &[&Concept], asked: &[&Attempt]) -> String {
    let Some(card) = concept.cards.first() else { return String::new() };
    let kind = match card.kind {
        Kind::Recall => "recall",
        Kind::Problem => "problem",
        Kind::Write => "explanation",
    };
    let mut said = format!("<slide>\n{}\n</slide>\n\n<concept title=\"{}\" kind=\"{kind}\">\n", concept.slide.trim(), concept.title);
    said.push_str(&format!("<question>\n{}\n</question>\n", card.q.trim()));
    if !card.steps.is_empty() {
        said.push_str(&format!("<steps>\n{}\n</steps>\n", card.steps.iter().map(|step| format!("- {}", step.trim())).collect::<Vec<_>>().join("\n")));
    }
    said.push_str(&format!("<answer>\n{}\n</answer>\n", card.a.trim()));
    if !card.points.is_empty() {
        said.push_str(&format!("<points>\n{}\n</points>\n", card.points.iter().map(|point| format!("- {}", point.trim())).collect::<Vec<_>>().join("\n")));
    }
    said.push_str("</concept>\n\n");
    if let Some(cite) = card.cite.as_ref().filter(|cite| !cite.quote.trim().is_empty()) {
        said.push_str(&format!("<source_passage>\n{}\n</source_passage>\n\n", cite.quote.trim()));
    }
    if !needs.is_empty() {
        said.push_str("<prerequisites>\n");
        for need in needs {
            let Some(card) = need.cards.first() else { continue };
            said.push_str(&format!("<prerequisite title=\"{}\">\nQ: {}\nA: {}\n</prerequisite>\n", need.title, card.q.trim(), card.a.trim()));
        }
        said.push_str("</prerequisites>\n\n");
    }
    if !asked.is_empty() {
        said.push_str("<asked_before>\n");
        let latest = asked.len().saturating_sub(2);
        for (at, attempt) in asked.iter().enumerate() {
            let q = attempt.q.as_deref().unwrap_or(card.q.as_str()).trim();
            let score = attempt.score.map_or("not scored".to_string(), |score| format!("{score:.0}/100"));
            said.push_str(&format!("<question score=\"{score}\">\n{q}\n</question>\n"));
            if at >= latest && !attempt.answer.trim().is_empty() {
                said.push_str(&format!("<learner_wrote>\n{}\n</learner_wrote>\n", attempt.answer.trim()));
            }
            if at >= latest && !attempt.feedback.trim().is_empty() {
                said.push_str(&format!("<grader_said>\n{}\n</grader_said>\n", attempt.feedback.trim()));
            }
        }
        said.push_str("</asked_before>\n\n");
    }
    said.push_str("Write the question for its next review.");
    said
}

/// The writer's answer, read: the question, kept with the written card's kind and source, by an
/// id of its own (`at`, when it was written).
pub fn read(said: &str, concept: &Concept, at: i64) -> Option<Card> {
    let first = concept.cards.first()?;
    let (start, end) = (said.find('{')?, said.rfind('}')?);
    let value: Value = serde_json::from_str(said.get(start..=end)?).ok()?;
    let text = |key: &str| value[key].as_str().map(|text| text.trim().to_string()).filter(|text| !text.is_empty());
    let list = |key: &str| value[key].as_array().map(|items| items.iter().filter_map(|item| Some(item.as_str()?.trim().to_string())).filter(|item| !item.is_empty()).collect()).unwrap_or_default();
    Some(Card { id: format!("w{at}"), kind: first.kind, q: text("q")?, steps: list("steps"), a: text("a")?, points: list("points"), cite: first.cite.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_read_from_what_it_says_and_keeps_the_kind_and_source() {
        let card = Card { id: "first".into(), kind: Kind::Problem, q: "Compute $f(2)$.".into(), a: "4".into(), ..Card::default() };
        let concept = Concept { id: "c".into(), title: "C".into(), cards: vec![card], ..Concept::default() };
        let read = read("Here: {\"q\": \"Compute $f(3)$.\", \"steps\": [\"Square it.\"], \"a\": \"9\", \"points\": []}", &concept, 7).unwrap();
        assert_eq!((read.id.as_str(), read.kind, read.q.as_str(), read.steps.len()), ("w7", Kind::Problem, "Compute $f(3)$.", 1));
        assert!(super::read("{\"q\": \"\"}", &concept, 7).is_none());
    }
}

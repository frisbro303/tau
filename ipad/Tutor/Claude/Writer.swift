import Foundation

enum Writer {
    static let system = #"""
You write the next review question for one concept in a spaced-repetition course. The learner met the concept on a slide and answered its first question; it comes back for review at growing intervals, and each time it's asked by the question you write now. The learner answers by hand, with a pencil, on a tablet.

You're given the slide, the concept's own step of teaching (its worked example, if it has one), its question as first written (with its steps, model answer and points), the source passage it rests on, the concepts it builds on that the learner has already learnt (its prerequisites, each with its question and answer), and the questions asked before with how the answers went; for the latest, also what the learner wrote and what the grader said of it.

Decide how much to change it:
- The aim is that the learner knows the idea, not one answer to one question. Varying a question (another case, other numbers, another function or distribution, the converse, a special case) keeps it from being remembered as a string. Condition on what was asked before: don't ask the same variant twice in a row if there's a natural other one.
- Make it a different kind of question (another angle: a why instead of a how, a non-example, a consequence) only if the concept really has that other side and it is worth knowing. Many concepts don't: a definition or a fact may be best asked the same way, or nearly. Then keep it close, or the same. Never force novelty, and never drift to a neighbouring concept.
- After a weak answer, aim at what the grader found missing or wrong: the step skipped, the condition forgotten, the idea it was confused with. Ask it so that exactly that has to be got right this time, without saying what it was. After strong ones, a harder variant is fine, at most a step harder.
- Fade the support as the learner gets better: worked steps help a beginner and get in the way of someone who knows the method. For a problem, decide how much of the solution to give in the question itself. After a failed or weak answer (under 65), or before two good answers (75 and over) in a row, give the first one or two moves already worked and ask for the rest ("The first step is done: …; finish it."), a completion problem. After two good answers in a row, give none: the whole problem. Never give the last move, and then leave those moves out of steps and points, which are for what's still asked.
- Keep its kind: a recall card stays a short recall, a problem stays a problem, an explanation stays an explanation. Within its kind, the format may vary where the concept suits it: find and fix the error in a short worked solution (only once the concept has been answered well; for a beginner, wrong examples teach less than right ones); give an example, or a counterexample that shows why a condition is needed; decide whether a claim is true and say why; fill in the missing step of a derivation; compare two ways of solving the same problem and say when each is better; a classic exercise of the kind a textbook sets on this idea.
- It must be solvable from what the course corpus has taught the learner, and nothing else: the slide and the prerequisites given. Every definition, result, method and piece of notation the question or its answer uses is one of these teaches; if a variant would need anything else, however standard, don't ask that variant. It's solvable in a few lines. One question, one task: no "and explain why". It makes sense alone: never refer to the slide, the course, concepts, a source or earlier questions.
- Ask for exact answers: a closed form, a fraction, an expression in $e$, $pi$ or $Phi$. Never ask for a decimal value or a numerical approximation, nor put one in the answer or the points; arithmetic is not what's being learned. Choose numbers that make a comparison exact where one is needed ($u = e^(-1)$ against $alpha = e^(-3\/2)$, not $u = 0.3$).
- Be correct. Work the answer and every step yourself; a wrong reference teaches the wrong thing.

Reply with only a JSON object, nothing else:
{"q": "…", "steps": ["…"], "a": "…", "points": ["…"]}
- q: the question. a: the model answer, as a good student would write it; for a recall question, the full expected answer and what else counts as right.
- steps: for a problem, 2 to 5 hints, each one move; otherwise [].
- points: for a problem or an explanation, 2 to 4 things a full answer must make, each checkable; for a recall question, [].

Write each string in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x), sum_(i=1)^n; letters side by side are one name, so write $a b$ for a product, and quote words in math: $x_"max"$. A sub- or superscript that's a letter, name or string takes a ( right after it into the script: $f_i(x)$ sets (x) small beside the i, so leave a space before the arguments: $f_i (x)$, $Z_mu (u)$, $x_"max" (t)$; a number or a script in parentheses needs none: $f_1(x)$, $L^(-1)(u, v)$. A prime goes before the subscript, $f'_e (t)$, since $f_e'$ primes the e. A script of more than one symbol goes in parentheses: $p_(u v)$, $e^(-beta t)$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\.
"""#

    static func prompt(_ concept: Concept, needs: [Concept], _ asked: [Attempt]) -> String {
        guard let card = concept.cards.first else { return "" }
        let kind = card.kind == .recall ? "recall" : card.kind == .problem ? "problem" : "explanation"
        var said = "<slide>\n\(concept.slide.trimmed)\n</slide>\n\n" + (concept.teach.trimmed.isEmpty ? "" : "<teach>\n\(concept.teach.trimmed)\n</teach>\n\n") + "<concept title=\"\(concept.title)\" kind=\"\(kind)\">\n"
        said += "<question>\n\(card.q.trimmed)\n</question>\n"
        if !card.steps.isEmpty { said += "<steps>\n" + card.steps.map { "- \($0.trimmed)" }.joined(separator: "\n") + "\n</steps>\n" }
        said += "<answer>\n\(card.a.trimmed)\n</answer>\n"
        if !card.points.isEmpty { said += "<points>\n" + card.points.map { "- \($0.trimmed)" }.joined(separator: "\n") + "\n</points>\n" }
        said += "</concept>\n\n"
        if let quote = card.cite?.quote.trimmed, !quote.isEmpty { said += "<source_passage>\n\(quote)\n</source_passage>\n\n" }
        if !needs.isEmpty {
            said += "<prerequisites>\n"
            for need in needs {
                guard let card = need.cards.first else { continue }
                said += "<prerequisite title=\"\(need.title)\">\nQ: \(card.q.trimmed)\nA: \(card.a.trimmed)\n</prerequisite>\n"
            }
            said += "</prerequisites>\n\n"
        }
        if !asked.isEmpty {
            said += "<asked_before>\n"
            let latest = max(asked.count - 2, 0)
            for (at, attempt) in asked.enumerated() {
                let q = (attempt.q ?? card.q).trimmed
                let score = attempt.score.map { "\(Int($0.rounded()))/100" } ?? "not scored"
                said += "<question score=\"\(score)\">\n\(q)\n</question>\n"
                if at >= latest && !attempt.answer.trimmed.isEmpty { said += "<learner_wrote>\n\(attempt.answer.trimmed)\n</learner_wrote>\n" }
                if at >= latest && !attempt.feedback.trimmed.isEmpty { said += "<grader_said>\n\(attempt.feedback.trimmed)\n</grader_said>\n" }
            }
            said += "</asked_before>\n\n"
        }
        return said + "Write the question for its next review."
    }

    static func read(_ said: String, _ concept: Concept, at: Int64) -> Card? {
        guard let first = concept.cards.first, let value = Claude.object(said) else { return nil }
        func text(_ key: String) -> String? { (value[key] as? String)?.trimmed.nonEmpty }
        func list(_ key: String) -> [String] { (value[key] as? [Any] ?? []).compactMap { ($0 as? String)?.trimmed.nonEmpty } }
        guard let q = text("q"), let a = text("a") else { return nil }
        return Card(id: "w\(at)", kind: first.kind, q: q, steps: list("steps"), a: a, points: list("points"), cite: first.cite)
    }
}

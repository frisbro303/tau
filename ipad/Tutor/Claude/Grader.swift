import Foundation

struct Mark: Codable, Equatable {
    var line: Int
    var quote: String
    var ok: Bool
    var note: String
}

struct Verdict: Codable, Equatable {
    var transcript: String = ""
    var marks: [Mark] = []
    var verdict: String = ""
    var feedback: String = ""
    var score: Double?
    var uses: [Use] = []

    struct Use: Codable, Equatable {
        var id: String
        var score: Double
    }
}

enum Grader {
    static let system = #"""
You mark a learner's handwritten work on an exercise in a spaced-repetition course, as a good teacher marks a sheet with a red pen: an explanation, a derivation or an argument, written by hand with a pencil on a tablet.

The work comes as one or more pictures of a ruled sheet, in order, top to bottom. Every ruled line has its number in the left margin; the numbering runs on from one picture to the next. Read it first, then judge it:
- Transcribe the handwriting faithfully into Typst, line by line as written (one line of Typst per written line, blank written lines left out), math in $…$. Copy what's written, errors included: never correct, complete or tidy it, and never fill in what the learner didn't write. Where a symbol is truly illegible, write [?] for it. If a reading is uncertain between two that matter for the grade (a sign, an exponent, a subscript), pick the one the context makes likelier and read it charitably; don't mark the learner down for your own misreading.
- Crossed-out writing (struck through or scribbled over) is not part of the answer: leave it out of the transcript and don't mark it.
- Some sheets come with printed matter on their first lines (a worked solution to check, a derivation with gaps, a half-done problem, a figure), given in <printed_on_sheet>. The print isn't the learner's work; what they wrote on and around it is. Transcribe only the handwriting, and say in square brackets what it does to the print where that matters: [circles "$2x$" on line 3], [writes in the gap on line 4:] …, [crosses out line 5]. Judge the answer as the print and the handwriting together.
- Then mark the work as transcribed.

You're given what was taught (the concept's slide, and its own step of teaching after it, if any), the exercise, a reference answer, the points a full answer makes, and the source passage it rests on. Judge the work on its own terms:
- The rule above all: is the work a correct answer to the question as it's stated? If it can be read so, it's right, whatever the reference says. The reference is one correct answer, not the only one: a different notation or convention (a normalizing constant written $Z$ or as $1\/K$, $P(x) = f(x)\/Z$ or $P(x) = K f(x)$), an equivalent form, another correct route or other correct wording is as good as the reference's, and is never marked down for differing from it. Only what the question itself asks for can be missing.
- The points are the substance a full answer makes, not its wording or symbols: a point is made if the work makes it in any equivalent form.
- Check every step of an argument or computation. Mark the first real error precisely: where it is and why it's wrong.
- Reward understanding, not length or vocabulary. A correct claim with no reason, where the exercise asks why, is a gap. Handwritten work is terse: abbreviations, arrows and shorthand a teacher would accept are fine.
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
{"transcript": "…", "marks": [{"line": 3, "quote": "…", "ok": true, "note": "…"}], "verdict": "…", "feedback": "…", "score": 80, "uses": [{"id": "…", "score": 90}]}
- transcript: the handwriting in Typst, lines separated by \n. Empty if nothing is written.
- marks: 1 to 5 of them, in the order of the work: a tick (ok true) on a step that's right and matters, a cross (ok false) on each error or gap. line is the number in the margin of the ruled line it's on; quote is the part of the transcript it's on, a few words up to a line; note is a few words to the learner, as a teacher writes in the margin ("sign flipped", "why?", "yes: the constant drops").
- verdict: one short sentence.
- feedback: at most 80 words, to the learner as "you": what's missing or wrong and why, and, below 90, the one thing to fix first. Don't restate the reference answer wholesale. Empty if there's nothing to add.
- score: the number, 0 to 100.
- uses: the prerequisites used, each by its id as given and scored 0 to 100 on the same scale; [] if none.

Write the transcript, notes, verdict and feedback in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x); letters side by side are one name, so write $a b$ for a product. A sub- or superscript that's a letter, name or string takes a ( right after it into the script: $f_i(x)$ sets (x) small beside the i, so leave a space before the arguments: $f_i (x)$, $Z_mu (u)$, $x_"max" (t)$; a number or a script in parentheses needs none: $f_1(x)$, $L^(-1)(u, v)$. A prime goes before the subscript, $f'_e (t)$, since $f_e'$ primes the e. A script of more than one symbol goes in parentheses: $p_(u v)$, $e^(-beta t)$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\.
"""#

    static func prompt(_ concept: Concept, _ card: Card, needs: [Concept], pictures: Int, lines: Int, printed: Int = 0) -> String {
        var said = "<concept title=\"\(concept.title)\">\n\(concept.slide.trimmed)\(concept.teach.trimmed.isEmpty ? "" : "\n\n" + concept.teach.trimmed)\n</concept>\n\n<exercise>\n\(card.q.trimmed)\n</exercise>\n\n"
        if card.kind == .recall { said += "<recall/>\n\n" }
        if !card.steps.isEmpty {
            said += "<reference_steps>\n" + card.steps.enumerated().map { "\($0.offset + 1). \($0.element.trimmed)" }.joined(separator: "\n") + "\n</reference_steps>\n\n"
        }
        if !card.a.trimmed.isEmpty { said += "<reference_answer>\n\(card.a.trimmed)\n</reference_answer>\n\n" }
        if !card.points.isEmpty {
            said += "<points>\n" + card.points.map { "- \($0.trimmed)" }.joined(separator: "\n") + "\n</points>\n\n"
        }
        if let quote = card.cite?.quote.trimmed, !quote.isEmpty { said += "<source_passage>\n\(quote)\n</source_passage>\n\n" }
        if !needs.isEmpty {
            said += "<prerequisites>\n"
            for (at, need) in needs.enumerated() {
                guard let c = need.cards.first else { continue }
                said += "<prerequisite id=\"p\(at + 1)\" title=\"\(need.title)\">\nQ: \(c.q.trimmed)\nA: \(c.a.trimmed)\n</prerequisite>\n"
            }
            said += "</prerequisites>\n\n"
        }
        if printed > 0 && !card.sheet.trimmed.isEmpty {
            said += "<printed_on_sheet lines=\"1 to \(printed)\">\n\(card.sheet.trimmed)\n</printed_on_sheet>\n\n"
        }
        said += "<learner_work>\nThe learner's handwriting is in the \(pictures == 1 ? "picture" : "\(pictures) pictures") above: lines 1 to \(lines) of the sheet.\(printed > 0 ? " Lines 1 to \(printed) came printed with what's in <printed_on_sheet>; the print is not the learner's work, but what they wrote on it is." : "")\n</learner_work>"
        return said
    }

    static func read(_ said: String) -> Verdict? {
        guard let value = Claude.object(said) else { return nil }
        var verdict = Verdict()
        verdict.transcript = (value["transcript"] as? String ?? "").trimmed
        verdict.marks = (value["marks"] as? [[String: Any]] ?? []).compactMap { mark in
            let line = Int(Claude.number(mark["line"]) ?? 0)
            let quote = mark["quote"] as? String ?? ""
            if line == 0 && quote.isEmpty { return nil }
            return Mark(line: line, quote: quote, ok: mark["ok"] as? Bool ?? false, note: mark["note"] as? String ?? "")
        }
        verdict.verdict = (value["verdict"] as? String ?? "").trimmed
        verdict.feedback = (value["feedback"] as? String ?? "").trimmed
        if let score = Claude.number(value["score"]) {
            verdict.score = min(max(score, 0), 100)
        } else if let grade = Claude.number(value["grade"]) {
            verdict.score = Review(card: "", at: 0, grade: Int(grade)).scoreOrGrade
        }
        verdict.uses = (value["uses"] as? [[String: Any]] ?? []).compactMap { used in
            guard let id = (used["id"] as? String)?.trimmed, let score = Claude.number(used["score"]) else { return nil }
            return Verdict.Use(id: id, score: min(max(score, 0), 100))
        }
        return verdict
    }
}

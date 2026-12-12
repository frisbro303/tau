import Foundation

enum Claude {
    static let defaultModel = "claude-opus-5-5"

    struct Failure: Error, LocalizedError {
        let message: String
        let retry: Bool
        var errorDescription: String? { message }
    }

    struct Image {
        let png: Data
    }

    static func ask(key: String, model: String, system: String, text: String, images: [Image] = [], maxTokens: Int = 4096) async throws -> String {
        var content: [[String: Any]] = images.map { image in
            ["type": "image", "source": ["type": "base64", "media_type": "image/png", "data": image.png.base64EncodedString()]]
        }
        content.append(["type": "text", "text": text])
        let body: [String: Any] = [
            "model": model,
            "max_tokens": maxTokens,
            "system": system,
            "messages": [["role": "user", "content": content]],
        ]
        let json = try await call(key: key, body: body, timeout: 300)
        let blocks = json["content"] as? [[String: Any]] ?? []
        return blocks.compactMap { $0["type"] as? String == "text" ? $0["text"] as? String : nil }.joined()
    }

    static func call(key: String, body: [String: Any], timeout: TimeInterval) async throws -> [String: Any] {
        var request = URLRequest(url: URL(string: "https://api.anthropic.com/v1/messages")!)
        request.httpMethod = "POST"
        request.timeoutInterval = timeout
        request.setValue(key, forHTTPHeaderField: "x-api-key")
        request.setValue("2023-06-01", forHTTPHeaderField: "anthropic-version")
        request.setValue("application/json", forHTTPHeaderField: "content-type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        var wait: UInt64 = 2
        for attempt in 0..<5 {
            let data: Data
            let response: URLResponse
            do {
                (data, response) = try await URLSession.shared.data(for: request)
            } catch {
                throw Failure(message: "Couldn't reach Claude: \(error.localizedDescription)", retry: true)
            }
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            if status == 200, let json { return json }
            let message = (json?["error"] as? [String: Any])?["message"] as? String ?? "HTTP \(status)"
            let transient = status == 429 || status == 529 || status >= 500
            if transient && attempt < 4 {
                try await Task.sleep(nanoseconds: wait * 1_000_000_000)
                wait *= 2
                continue
            }
            throw Failure(message: "Claude: \(message)", retry: transient)
        }
        throw Failure(message: "Claude is busy", retry: true)
    }

    static func object(_ said: String) -> [String: Any]? {
        guard let start = said.firstIndex(of: "{"), let end = said.lastIndex(of: "}"), start < end else { return nil }
        return (try? JSONSerialization.jsonObject(with: Data(said[start...end].utf8))) as? [String: Any]
    }

    static func number(_ value: Any?) -> Double? {
        if let n = value as? NSNumber { return n.doubleValue }
        if let s = value as? String { return Double(s.trimmingCharacters(in: .whitespaces)) }
        return nil
    }
}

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
- Then mark the work as transcribed.

You're given what was taught (the concept's slide), the exercise, a reference answer, the points a full answer makes, and the source passage it rests on. Judge the work on its own terms:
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

    static func prompt(_ concept: Concept, _ card: Card, needs: [Concept], pictures: Int, lines: Int) -> String {
        var said = "<concept title=\"\(concept.title)\">\n\(concept.slide.trimmed)\n</concept>\n\n<exercise>\n\(card.q.trimmed)\n</exercise>\n\n"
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
        said += "<learner_work>\nThe learner's handwriting is in the \(pictures == 1 ? "picture" : "\(pictures) pictures") above: lines 1 to \(lines) of the sheet.\n</learner_work>"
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

enum Writer {
    static let system = #"""
You write the next review question for one concept in a spaced-repetition course. The learner met the concept on a slide and answered its first question; it comes back for review at growing intervals, and each time it's asked by the question you write now. The learner answers by hand, with a pencil, on a tablet.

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

Write each string in Typst markup, not Markdown or LaTeX: *bold*, _italic_; math as $x^2$, $nabla_x log p(x)$, frac(a, b), sqrt(x), sum_(i=1)^n; letters side by side are one name, so write $a b$ for a product, and quote words in math: $x_"max"$. A sub- or superscript that's a letter, name or string takes a ( right after it into the script: $f_i(x)$ sets (x) small beside the i, so leave a space before the arguments: $f_i (x)$, $Z_mu (u)$, $x_"max" (t)$; a number or a script in parentheses needs none: $f_1(x)$, $L^(-1)(u, v)$. A prime goes before the subscript, $f'_e (t)$, since $f_e'$ primes the e. A script of more than one symbol goes in parentheses: $p_(u v)$, $e^(-beta t)$. Escape a literal $, #, @, * or _ with a backslash. In JSON a backslash is written \\.
"""#

    static func prompt(_ concept: Concept, needs: [Concept], _ asked: [Attempt]) -> String {
        guard let card = concept.cards.first else { return "" }
        let kind = card.kind == .recall ? "recall" : card.kind == .problem ? "problem" : "explanation"
        var said = "<slide>\n\(concept.slide.trimmed)\n</slide>\n\n<concept title=\"\(concept.title)\" kind=\"\(kind)\">\n"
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

extension String {
    var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
    var nonEmpty: String? { isEmpty ? nil : self }
}

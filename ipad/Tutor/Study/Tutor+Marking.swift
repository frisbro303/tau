import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func resumeMarking() {
        guard able, marker == nil, !saved.marking.isEmpty else { return }
        marker = Task { [weak self] in
            await self?.markAll()
            self?.marker = nil
        }
    }

    func markAll() async {
        while able, let job = saved.marking.first {
            grading = "Marking \(saved.marking.count == 1 ? "an answer" : "\(saved.marking.count) answers")…"
            let images = job.pictures.compactMap { try? Data(contentsOf: Store.work.appendingPathComponent($0.file)) }.map { Claude.Image(png: $0) }
            do {
                let said = try await Claude.ask(key: apiKey, model: model, system: Grader.system, text: job.prompt, images: images)
                if let verdict = Grader.read(said) {
                    marked(job, verdict: verdict, error: nil)
                } else if job.failures >= 2 {
                    marked(job, verdict: nil, error: "Its answer couldn't be read.")
                } else {
                    saved.marking[0].failures += 1
                }
            } catch let failure as Claude.Failure where failure.retry {
                saved.marking[0].error = failure.message
                grading = "Will mark when Claude can be reached."
                persist()
                return
            } catch {
                if job.failures >= 2 {
                    marked(job, verdict: nil, error: error.localizedDescription)
                } else {
                    saved.marking[0].failures += 1
                    saved.marking[0].error = error.localizedDescription
                    grading = error.localizedDescription
                    persist()
                    return
                }
            }
        }
        grading = nil
    }

    func marked(_ job: Job, verdict: Verdict?, error: String?) {
        saved.marking.removeAll { $0.at == job.at && $0.key == job.key }
        if let verdict {
            let score = verdict.score ?? 75
            let marks = verdict.marks.map { "\($0.ok ? "✓" : "✗") line \($0.line) “\($0.quote.trimmed)”: \($0.note.trimmed)" }.joined(separator: "\n")
            let implied = self.implied(job, verdict)
            let used = implied.compactMap { pair -> String? in
                let (folder, review) = pair
                guard let c = course(folder)?.concept(review.concept)?.1 else { return nil }
                let s = review.score ?? 0
                return "\(s >= 50 ? "✓" : "✗") \(c.title) (\(Int(s.rounded())))"
            }
            let usedText = used.isEmpty ? "" : "Also used: " + used.joined(separator: ", ")
            let feedback = [verdict.verdict, verdict.feedback, marks, usedText].filter { !$0.isEmpty }.joined(separator: "\n\n")
            let grade = gradeOf(score)
            let attempt = Attempt(card: job.key, at: job.at, q: job.card.q, a: job.card.a, answer: verdict.transcript, feedback: feedback, grade: grade, score: score)
            let review = Review(card: job.key, at: job.at, grade: grade, score: score)
            if let line = jsonLine(attempt) { Store.append(job.folder, "answers.jsonl", line) }
            if let line = jsonLine(review) { Store.append(job.folder, "reviews.jsonl", line) }
            for (folder, review) in implied {
                if let line = jsonLine(review) { Store.append(folder, "reviews.jsonl", line) }
            }
            if let course = course(job.folder) {
                course.review(review, offset)
                course.attempts.append(attempt)
            }
            for (folder, review) in implied { course(folder)?.review(review, offset) }
        }
        saved.returned.append(Returned(at: job.at, folder: job.folder, key: job.key, card: job.card, answer: verdict?.transcript ?? "", verdict: verdict, error: error, pictures: job.pictures))
        persist()
        objectWillChange.send()
        prepare()
        if let s = sheet, s.current == nil, s.queue.isEmpty, !s.browsing {
            step()
            if sheet?.current == nil {
                refill()
                if sheet?.queue.isEmpty == false { step() }
            }
        }
    }

    func implied(_ job: Job, _ verdict: Verdict) -> [(String, Review)] {
        let via = "\(job.folder)/\(job.key)"
        var out: [(String, Review)] = []
        for use in verdict.uses {
            guard use.id.hasPrefix("p"), let n = Int(use.id.dropFirst()), n >= 1, n <= job.needs.count, job.needs[n - 1].count == 2 else { continue }
            let (folder, concept) = (job.needs[n - 1][0], job.needs[n - 1][1])
            if out.contains(where: { $0.0 == folder && $0.1.concept == concept }) { continue }
            out.append((folder, Review(card: cardKey(concept, FIRST), at: job.at, grade: gradeOf(use.score), score: use.score, via: via)))
        }
        return out
    }
}

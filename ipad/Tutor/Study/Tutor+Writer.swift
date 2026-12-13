import Foundation
import PencilKit
import SwiftUI

extension Tutor {
    func prepare() {
        guard able else { return }
        let marking = self.marking
        let fm = FileManager.default
        for course in courses {
            for c in course.concepts {
                let key = "\(course.folder)|\(c.id)"
                guard let card = saved.prepared[key], let written = Int64(card.id.dropFirst()) else { continue }
                let file = Store.tutor.appendingPathComponent(course.folder).appendingPathComponent("\(c.lesson).json")
                if let edited = (try? fm.attributesOfItem(atPath: file.path))?[.modificationDate] as? Date, Int64(edited.timeIntervalSince1970 * 1000) > written {
                    saved.prepared.removeValue(forKey: key)
                }
            }
        }
        let fsrs = Fsrs()
        let horizon = today + 1
        for course in courses {
            for c in course.concepts {
                let key = "\(course.folder)|\(c.id)"
                guard let state = course.states[c.id], fsrs.retrievability(Double(horizon - state.lastDay), state.memory.stability) < Fsrs.retention, saved.prepared[key] == nil, !marking.contains(key) else { continue }
                if writingQueue.contains(where: { $0.0 == course.folder && $0.1 == c.id }) { continue }
                writingQueue.append((course.folder, c.id))
            }
        }
        guard writer == nil, !writingQueue.isEmpty else { return }
        writer = Task { [weak self] in
            await self?.writeAll()
            self?.writer = nil
        }
    }

    func writeAll() async {
        while able, !writingQueue.isEmpty {
            let (folder, id) = writingQueue.removeFirst()
            guard let course = course(folder), let c = course.concept(id)?.1 else { continue }
            let asked = Array(course.attempts.filter { conceptOf($0.card) == id }.suffix(6))
            do {
                let needs = self.needs(folder, id).compactMap { self.course($0.0)?.concept($0.1)?.1 }
                let said = try await Claude.ask(key: apiKey, model: model, system: Writer.system, text: Writer.prompt(c, needs: needs, asked))
                if let card = Writer.read(said, c, at: wall) {
                    saved.prepared["\(folder)|\(id)"] = card
                    persist()
                }
            } catch {
                writingQueue.removeAll()
                return
            }
        }
    }

    #if DEBUG
    func demoMark(_ said: String) {
        guard case let (_, _, card)? = card(), case .card(let folder, let key)? = sheet?.current else { return }
        let at = wall
        let job = Job(folder: folder, key: key, card: card, at: at, prompt: "", needs: [], pictures: canvas.pictures(prefix: "\(at)"))
        removeDraft(folder, key)
        next()
        marked(job, verdict: Grader.read(said), error: nil)
    }
    #endif

    func woke() {
        tick = Date()
        resumeMarking()
    }
}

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
                let key = course.ref(c).key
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
                let ref = course.ref(c)
                guard let state = course.states[c.id], fsrs.retrievability(Double(horizon - state.lastDay), state.memory.stability) < Fsrs.retention, saved.prepared[ref.key] == nil, !marking.contains(ref), !writingQueue.contains(ref) else { continue }
                writingQueue.append(ref)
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
            let ref = writingQueue.removeFirst()
            guard case let (course, c)? = concept(ref) else { continue }
            let asked = Array(course.attempts.filter { conceptOf($0.card) == c.id }.suffix(6))
            do {
                let needs = self.needs(ref).map(\.1)
                let said = try await Claude.ask(key: apiKey, model: model, system: Writer.system, text: Writer.prompt(c, slide: slideText(course, c), needs: needs, asked))
                if let card = Writer.read(said, c, at: wall) {
                    saved.prepared[ref.key] = card
                    persist()
                }
            } catch {
                writingQueue.removeAll()
                return
            }
        }
    }

    func woke() {
        tick = Date()
        resumeMarking()
    }
}

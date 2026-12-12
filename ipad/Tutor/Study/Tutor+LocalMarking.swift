import Foundation
import UIKit

extension Tutor {
    var localOn: Bool { UserDefaults.standard.object(forKey: "localMarking") as? Bool ?? true }

    func setLocal(_ on: Bool) {
        UserDefaults.standard.set(on, forKey: "localMarking")
        objectWillChange.send()
        if on { resumeLocal() } else { pauseLocal() }
    }

    func queueLocal(_ job: Job) {
        guard localOn else { return }
        saved.localQueue.append(job)
        persist()
        resumeLocal()
    }

    func resumeLocal() {
        guard localOn, localTask == nil, !saved.localQueue.isEmpty, UIApplication.shared.applicationState != .background else { return }
        localTask = Task { [weak self] in
            await self?.markLocally()
            self?.localTask = nil
        }
    }

    func pauseLocal() {
        localTask?.cancel()
    }

    func localPending(_ at: Int64) -> Bool {
        saved.localQueue.contains { $0.at == at }
    }

    func markLocally() async {
        guard !saved.localQueue.isEmpty else { return }
        do {
            try await LocalModel.shared.load { fraction in
                Task { @MainActor [weak self] in
                    self?.localState = fraction < 1 ? "Downloading \(LocalModel.name): \(Int(fraction * 100))%" : "Loading \(LocalModel.name)…"
                }
            }
            localState = "\(LocalModel.name) is ready."
        } catch {
            localState = "\(LocalModel.name) couldn't be loaded: \(error.localizedDescription)"
            return
        }
        while localOn, !Task.isCancelled, let job = saved.localQueue.first {
            let images = job.pictures.map { Store.work.appendingPathComponent($0.file) }.filter { FileManager.default.fileExists(atPath: $0.path) }
            let started = Date()
            var mark = LocalMark(folder: job.folder, key: job.key, model: LocalModel.name)
            if images.isEmpty {
                mark.error = "Its pictures were gone."
            } else {
                do {
                    let said = try await LocalModel.shared.mark(system: Grader.system, prompt: job.prompt, images: images)
                    if Task.isCancelled { return }
                    mark.verdict = Grader.read(said)
                    if mark.verdict == nil {
                        mark.error = "Its answer couldn't be read."
                        mark.raw = String(said.prefix(4000))
                    }
                } catch {
                    if Task.isCancelled { return }
                    mark.error = error.localizedDescription
                }
            }
            mark.seconds = Date().timeIntervalSince(started)
            saved.localMarks["\(job.at)"] = mark
            saved.localQueue.removeAll { $0.at == job.at && $0.key == job.key }
            dropPictures(job.at)
            persist()
        }
        if saved.localQueue.isEmpty { await LocalModel.shared.unload() }
    }

    func dropPictures(_ at: Int64) {
        guard !saved.localQueue.contains(where: { $0.at == at }), !saved.marking.contains(where: { $0.at == at }), !saved.returned.contains(where: { $0.at == at }) else { return }
        let fm = FileManager.default
        let prefix = "\(at)-"
        for name in (try? fm.contentsOfDirectory(atPath: Store.work.path)) ?? [] where name.hasPrefix(prefix) {
            try? fm.removeItem(at: Store.work.appendingPathComponent(name))
        }
    }
}

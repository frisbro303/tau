import SwiftUI

@main
struct TutorApp: App {
    @StateObject private var tutor = Tutor()
    @Environment(\.scenePhase) private var phase
    private let clock = Timer.publish(every: 30, on: .main, in: .common).autoconnect()

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(tutor)
                .onReceive(clock) { _ in tutor.woke() }
                .task { await demo() }
                .onChange(of: phase) { _, now in
                    switch now {
                    case .active:
                        tutor.woke()
                        if tutor.sync.paired, tutor.sheet == nil { Task { await tutor.syncNow() } }
                    case .background:
                        tutor.saveDraft()
                        tutor.persist()
                    default:
                        break
                    }
                }
        }
    }

    @MainActor
    private func demo() async {
        #if DEBUG
        guard let steps = ProcessInfo.processInfo.environment["TUTOR_DEMO"] else { return }
        for step in steps.split(separator: ",") {
            try? await Task.sleep(nanoseconds: 2_500_000_000)
            switch step {
            case "study": tutor.study()
            case "on": tutor.on()
            case "turn": tutor.turn()
            case "back": tutor.page(-1)
            case "draw": tutor.canvas.demo()
            case "handin": tutor.handIn()
            case "desk": tutor.desk()
            case let tap where tap.hasPrefix("tap:"):
                let parts = tap.split(separator: ":").compactMap { Double($0) }
                if parts.count == 2 { NotificationCenter.default.post(name: .init("mapTap"), object: CGPoint(x: parts[0], y: parts[1])) }
            case "here":
                if let course = tutor.courses.first(where: { tutor.nextNew($0) != nil }), let at = tutor.nextNew(course) { tutor.learnHere(course.folder, course.concepts[at].id) }
            case "grade": tutor.grade(3)
            case "mark":
                if let said = try? String(contentsOfFile: "/tmp/gradertest/said.json", encoding: .utf8) { tutor.demoMark(said) }
            case "sync": await tutor.syncNow()
            case let step where step.hasPrefix("pair:"):
                let parts = step.split(separator: ":").map(String.init)
                tutor.sync.pair(service: "", address: "\(parts[1]):\(parts[2])", code: parts[3])
            case let step where step.hasPrefix("service:"):
                let parts = step.split(separator: ":").map(String.init)
                tutor.sync.pair(service: parts[1], address: "", code: parts[2])
            default: break
            }
        }
        #endif
    }
}

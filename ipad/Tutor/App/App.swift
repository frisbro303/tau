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
                .onChange(of: phase) { _, now in
                    switch now {
                    case .active:
                        tutor.woke()
                        tutor.resumed()
                    case .background:
                        tutor.paused()
                        tutor.saveDraft()
                        tutor.persist()
                    default:
                        break
                    }
                }
        }
    }
}

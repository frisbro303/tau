import PencilKit
import SwiftUI

struct RootView: View {
    @EnvironmentObject var tutor: Tutor

    var body: some View {
        ZStack {
            Paper.paper.ignoresSafeArea()
            if tutor.sheet == nil {
                DeskView()
            } else {
                StudyView()
            }
        }
        .preferredColorScheme(.light)
        .tint(Color(red: 0.16, green: 0.36, blue: 0.69))
    }
}

struct Pill: ButtonStyle {
    var primary = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.system(size: 16, weight: primary ? .semibold : .regular))
            .padding(.horizontal, 16)
            .padding(.vertical, 9)
            .background(primary ? Color.accentColor : Color.black.opacity(0.06), in: Capsule())
            .foregroundStyle(primary ? Color.white : Paper.ink)
            .opacity(configuration.isPressed ? 0.7 : 1)
    }
}

// MARK: the desk

import PencilKit
import SwiftUI

struct RecallPage: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let concept: Concept
    @State private var height: CGFloat = 0

    var body: some View {
        GeometryReader { geo in
            let width = min(geo.size.width - 72, 900)
            VStack(spacing: 0) {
                ScrollView {
                    sides(width: width)
                        .background(GeometryReader { g in Color.clear.preference(key: HeightKey.self, value: g.size.height) })
                }
                .frame(height: min(max(height, 60), geo.size.height * (revealed ? 0.6 : 0.4)))
                .onPreferenceChange(HeightKey.self) { height = $0 }
                .background(Color.white.opacity(0.65))
                .overlay(alignment: .bottom) { Rectangle().fill(Color.black.opacity(0.08)).frame(height: 1) }
                ZStack(alignment: .bottom) {
                    PaperCanvas(model: tutor.canvas)
                    tools()
                }
            }
        }
    }

    var revealed: Bool { tutor.sheet?.revealed == true }

    var root: String { Store.tutor.appendingPathComponent(course.folder).path }

    func sides(width: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            TypstView(source: concept.recall.front, root: root, width: width, size: 18)
            if revealed {
                Divider()
                TypstView(source: concept.recall.back, root: root, width: width, size: 18)
            }
        }
        .padding(.horizontal, 36)
        .padding(.vertical, 20)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    func tools() -> some View {
        HStack(spacing: 10) {
            ToolBar(canvas: tutor.canvas)
            Spacer()
            if revealed {
                ForEach(Array(["Again", "Hard", "Good", "Easy"].enumerated()), id: \.offset) { at, name in
                    Button(name) { tutor.grade(at + 1) }
                        .buttonStyle(Pill(primary: at == 2))
                        .fixedSize()
                        .keyboardShortcut(KeyEquivalent(Character("\(at + 1)")), modifiers: [])
                }
            } else {
                Button("Show answer") { tutor.reveal() }
                    .buttonStyle(Pill(primary: true))
                    .fixedSize()
                    .keyboardShortcut(.space, modifiers: [])
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: Capsule())
        .padding(14)
    }
}

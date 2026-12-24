import SwiftUI

struct RecallPage: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let concept: Concept

    var body: some View {
        GeometryReader { geo in
            let width = min(geo.size.width - 72, 760)
            ZStack(alignment: .bottom) {
                ScrollView {
                    sides(width: width)
                        .frame(maxWidth: .infinity)
                        .frame(minHeight: geo.size.height * 0.7)
                        .padding(.bottom, 90)
                }
                buttons()
            }
        }
    }

    var revealed: Bool { tutor.sheet?.revealed == true }

    var root: String { Store.tutor.appendingPathComponent(course.folder).path }

    func sides(width: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            TypstView(source: concept.recall.front, root: root, width: width, size: 20)
            if revealed {
                Divider()
                TypstView(source: concept.recall.back, root: root, width: width, size: 20)
            }
        }
        .frame(width: width, alignment: .leading)
        .padding(.horizontal, 36)
        .padding(.vertical, 32)
        .background(Color.white.opacity(0.65), in: RoundedRectangle(cornerRadius: 14))
        .padding(.top, 40)
    }

    func buttons() -> some View {
        HStack(spacing: 10) {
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

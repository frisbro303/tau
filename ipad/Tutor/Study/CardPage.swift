import PencilKit
import SwiftUI

struct HeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = max(value, nextValue()) }
}

struct CardPage: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let concept: Concept
    let card: Card
    @State private var questionHeight: CGFloat = 0

    var body: some View {
        GeometryReader { geo in
            VStack(spacing: 0) {
                question(width: min(geo.size.width - 72, 900), cap: geo.size.height * 0.4)
                tools()
                PaperCanvas(model: tutor.canvas)
            }
        }
    }

    func question(width: CGFloat, cap: CGFloat) -> some View {
        ScrollView {
            questionBody(width: width)
                .background(GeometryReader { g in Color.clear.preference(key: HeightKey.self, value: g.size.height) })
        }
        .frame(height: min(max(questionHeight, 60), cap))
        .onPreferenceChange(HeightKey.self) { questionHeight = $0 }
        .background(Color.white.opacity(0.65))
        .overlay(alignment: .bottom) { Rectangle().fill(Color.black.opacity(0.08)).frame(height: 1) }
    }

    func questionBody(width: CGFloat) -> some View {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Spacer()
                    if let message = tutor.message {
                        Text(message).font(.callout).foregroundStyle(Paper.red)
                    }
                    Menu {
                        Section("Skip this question") {
                            Button("Too easy") { tutor.skip(.easy) }
                            Button("Bad question") { tutor.skip(.bad) }
                            Button("Not now") { tutor.skip(.later) }
                        }
                    } label: {
                        Image(systemName: "ellipsis")
                            .font(.system(size: 17))
                            .foregroundStyle(.secondary)
                            .frame(width: 32, height: 28)
                            .contentShape(Rectangle())
                    }
                }
                TypstView(source: card.q, root: Store.tutor.appendingPathComponent(course.folder).path, width: width, size: 18)
            }
            .padding(.horizontal, 36)
            .padding(.vertical, 20)
            .frame(maxWidth: .infinity, alignment: .leading)
    }


    @ViewBuilder
    func tools() -> some View {
        HStack(spacing: 10) {
            ToolBar(canvas: tutor.canvas)
            Spacer()
            if case .card? = tutor.sheet?.current, !concept.exercise, !tutor.reviewing(), !tutor.shelf().isEmpty {
                Button("Slide") { tutor.page(-1) }.buttonStyle(Pill()).fixedSize().keyboardShortcut("[", modifiers: .command)
            }
            Button("Hand in") { tutor.handIn() }
                .buttonStyle(Pill(primary: true))
                .fixedSize()
                .keyboardShortcut(.return, modifiers: .command)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity)
        .background(.ultraThinMaterial)
        .overlay(alignment: .bottom) { Rectangle().fill(Color.black.opacity(0.08)).frame(height: 1) }
    }
}

struct ToolBar: View {
    @ObservedObject var canvas: CanvasModel

    var body: some View {
        HStack(spacing: 6) {
            Button { canvas.pen() } label: { Image(systemName: "pencil.tip") }
                .buttonStyle(Pill(primary: !canvas.erasing))
            Button { canvas.eraser() } label: { Image(systemName: "eraser") }
                .buttonStyle(Pill(primary: canvas.erasing))
            Button { canvas.undo() } label: { Image(systemName: "arrow.uturn.backward") }
                .buttonStyle(Pill())
                .keyboardShortcut("z", modifiers: .command)
            Button { canvas.redo() } label: { Image(systemName: "arrow.uturn.forward") }
                .buttonStyle(Pill())
                .keyboardShortcut("z", modifiers: [.command, .shift])
            Button { canvas.clear() } label: { Image(systemName: "trash") }
                .buttonStyle(Pill())
                .disabled(canvas.empty)
        }
    }
}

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
        let turned = tutor.sheet?.turned == true
        GeometryReader { geo in
            HStack(spacing: 0) {
                VStack(spacing: 0) {
                    question(width: min((turned ? geo.size.width * 0.6 : geo.size.width) - 72, 900), cap: geo.size.height * 0.4)
                    ZStack(alignment: .bottom) {
                        PaperCanvas(model: tutor.canvas)
                        tools(turned: turned)
                    }
                }
                .frame(width: turned ? geo.size.width * 0.6 : geo.size.width)
                if turned {
                    Divider()
                    KeyPanel(course: course, card: card, width: geo.size.width * 0.4 - 48)
                }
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
                    Text(kindName.uppercased()).font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                    Spacer()
                    if let message = tutor.message {
                        Text(message).font(.callout).foregroundStyle(Paper.red)
                    }
                }
                TypstView(source: card.q, root: Store.tutor.appendingPathComponent(course.folder).path, width: width, size: 18)
            }
            .padding(.horizontal, 36)
            .padding(.vertical, 20)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    var kindName: String {
        switch card.kind {
        case .recall: return "Recall"
        case .problem: return "Problem"
        case .write: return "Explain"
        }
    }

    @ViewBuilder
    func tools(turned: Bool) -> some View {
        HStack(spacing: 10) {
            ToolBar(canvas: tutor.canvas)
            Spacer()
            if case .card? = tutor.sheet?.current, !tutor.shelf().isEmpty {
                Button("Slide") { tutor.page(-1) }.buttonStyle(Pill()).fixedSize().keyboardShortcut("[", modifiers: .command)
            }
            if !turned {
                Button(tutor.able ? "Hand in" : "Turn over") { tutor.handIn() }
                    .buttonStyle(Pill(primary: true))
                    .fixedSize()
                    .keyboardShortcut(.return, modifiers: .command)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: Capsule())
        .padding(14)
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

struct KeyPanel: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let card: Card
    let width: CGFloat

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("ANSWER").font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                TypstView(source: card.a, root: Store.tutor.appendingPathComponent(course.folder).path, width: width, size: 16)
                if !card.steps.isEmpty {
                    Text("STEPS").font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                    TypstView(source: card.steps.map { "+ \($0)" }.joined(separator: "\n"), width: width, size: 15)
                }
                if !card.points.isEmpty {
                    Text("A FULL ANSWER").font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
                    TypstView(source: card.points.map { "- \($0)" }.joined(separator: "\n"), width: width, size: 15)
                }
                if let cite = card.cite {
                    Text(course.reference(cite)).font(.footnote).foregroundStyle(.secondary)
                }
                if tutor.canGrade {
                    Text("HOW DID IT GO?").font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary).padding(.top, 10)
                    HStack(spacing: 8) {
                        ForEach(1...4, id: \.self) { grade in
                            Button(["Again", "Hard", "Good", "Easy"][grade - 1]) { tutor.grade(grade) }
                                .buttonStyle(Pill(primary: grade == 3))
                                .fixedSize()
                                .keyboardShortcut(KeyEquivalent(Character("\(grade)")), modifiers: [])
                        }
                    }
                }
            }
            .padding(24)
        }
        .background(Color.white.opacity(0.5))
    }
}

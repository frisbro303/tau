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
                if card.kind == .choose {
                    question(width: min(geo.size.width - 72, 900), cap: geo.size.height * 0.3)
                    ChoicePanel(course: course, card: card, width: min(geo.size.width - 96, 820))
                } else {
                    question(width: min(geo.size.width - 72, 900), cap: geo.size.height * 0.4)
                    ZStack(alignment: .bottom) {
                        PaperCanvas(model: tutor.canvas)
                        tools()
                    }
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
        case .choose: return "Choose"
        }
    }

    @ViewBuilder
    func tools() -> some View {
        HStack(spacing: 10) {
            ToolBar(canvas: tutor.canvas)
            Spacer()
            if case .card? = tutor.sheet?.current, !tutor.reviewing(), !tutor.shelf().isEmpty {
                Button("Slide") { tutor.page(-1) }.buttonStyle(Pill()).fixedSize().keyboardShortcut("[", modifiers: .command)
            }
            Button("Hand in") { tutor.handIn() }
                .buttonStyle(Pill(primary: true))
                .fixedSize()
                .keyboardShortcut(.return, modifiers: .command)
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

struct ChoicePanel: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let card: Card
    let width: CGFloat

    var body: some View {
        let chosen = tutor.sheet?.chosen
        let root = Store.tutor.appendingPathComponent(course.folder).path
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ForEach(Array(card.options.enumerated()), id: \.offset) { i, option in
                    Button { tutor.choose(i) } label: {
                        HStack(alignment: .top, spacing: 14) {
                            Text("\(i + 1)").font(.system(size: 15, weight: .semibold).monospacedDigit()).foregroundStyle(.secondary).frame(width: 18)
                            TypstView(source: option, root: root, width: width - 80, size: 17)
                            Spacer(minLength: 0)
                        }
                        .padding(16)
                        .background(fill(i, chosen), in: RoundedRectangle(cornerRadius: 12))
                        .overlay(RoundedRectangle(cornerRadius: 12).stroke(edge(i, chosen), lineWidth: chosen == nil ? 1 : 2))
                    }
                    .buttonStyle(.plain)
                    .disabled(chosen != nil)
                    .keyboardShortcut(KeyEquivalent(Character("\(i + 1)")), modifiers: [])
                }
                if let chosen {
                    Text(chosen == card.answer ? "Right." : "Not this one.")
                        .font(.system(size: 20, weight: .semibold, design: .serif))
                        .foregroundStyle(chosen == card.answer ? Color.green.opacity(0.8) : Paper.red)
                        .padding(.top, 8)
                    if !card.a.trimmed.isEmpty {
                        TypstView(source: card.a, root: root, width: width, size: 16)
                    }
                    HStack {
                        Spacer()
                        Button("Go on") { tutor.on() }
                            .buttonStyle(Pill(primary: true))
                            .keyboardShortcut(.return, modifiers: .command)
                    }
                }
            }
            .padding(.vertical, 24)
            .frame(width: width)
            .frame(maxWidth: .infinity)
        }
        .background(Paper.paper)
    }

    func fill(_ i: Int, _ chosen: Int?) -> Color {
        guard chosen != nil else { return Color.white.opacity(0.6) }
        if i == card.answer { return Color.green.opacity(0.12) }
        if i == chosen { return Paper.red.opacity(0.10) }
        return Color.white.opacity(0.4)
    }

    func edge(_ i: Int, _ chosen: Int?) -> Color {
        guard chosen != nil else { return Color.black.opacity(0.12) }
        if i == card.answer { return Color.green.opacity(0.7) }
        if i == chosen { return Paper.red }
        return Color.black.opacity(0.08)
    }
}

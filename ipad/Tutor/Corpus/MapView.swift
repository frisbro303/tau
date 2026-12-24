import SwiftUI

struct MapPick: Equatable {
    var area: String?
    var dot: MapDot?

    static func == (a: MapPick, b: MapPick) -> Bool {
        a.area == b.area && a.dot?.folder == b.dot?.folder && a.dot?.concept == b.dot?.concept
    }
}

struct MapView: View {
    @EnvironmentObject var tutor: Tutor
    let map: CorpusMap
    @State private var pick = MapPick()
    @State private var held: (folder: String, at: CGPoint)?

    var body: some View {
        ZStack(alignment: .bottom) {
            MapScroll(map: map, pick: $pick, lesson: { folder, concept in tutor.course(folder)?.concept(concept)?.lesson }, held: { folder, at in held = (folder, at) })
            bar
        }
        .overlay(alignment: .topLeading) {
            Color.clear
                .frame(width: 1, height: 1)
                .offset(x: held?.at.x ?? 0, y: held?.at.y ?? 0)
                .confirmationDialog(tutor.course(held?.folder ?? "")?.outline.title ?? "", isPresented: Binding(get: { held != nil }, set: { if !$0 { held = nil } }), titleVisibility: .visible) {
                    if let folder = held?.folder {
                        Button("Remove course", role: .destructive) {
                            tutor.removeCourse(folder)
                            pick = MapPick()
                        }
                    }
                } message: {
                    Text("It leaves the corpus; your answers and reviews are kept.")
                }
        }
        .background(Color.white.opacity(0.45), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color.black.opacity(0.07)))
        .clipShape(RoundedRectangle(cornerRadius: 14))
    }

    func scope(_ area: MapArea?) -> Scope {
        guard let area else { return .all }
        switch area.level {
        case 0: return .group(area.name)
        case 1: return area.folder.map { .course($0) } ?? .all
        default:
            if let folder = area.folder, let lesson = area.lesson { return .lesson(folder, lesson) }
            return .all
        }
    }

    var bar: some View {
        let area = map.areas.first { $0.key == pick.area }
        let scope = scope(area)
        let work = tutor.hasWork(scope)
        let kind = area.map { $0.level == 0 ? "A group of courses" : $0.level == 1 ? "A course" : "A slide" } ?? "All your courses"
        return HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                if let dot = pick.dot {
                    Text(dot.name).font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                    Text(area?.name ?? "").font(.callout).foregroundStyle(.secondary).lineLimit(1)
                } else {
                    Text(area?.name ?? "The corpus").font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(1)
                    Text(work || area?.level == 2 ? kind : "\(kind) · nothing to do now").font(.callout).foregroundStyle(.secondary)
                }
            }
            Spacer()
            actions(area, scope, work)
        }
        .foregroundStyle(Paper.ink)
        .padding(.horizontal, 18)
        .padding(.vertical, 10)
        .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 12))
        .padding(12)
    }

    @ViewBuilder
    func actions(_ area: MapArea?, _ scope: Scope, _ work: Bool) -> some View {
        if let area, area.level == 2, let folder = area.folder, let lesson = area.lesson, let course = tutor.course(folder), let first = course.lessonConcepts(lesson).first {
            let fresh = course.lessonConcepts(lesson).contains { !course.seen($0) }
            if lesson != EXERCISES {
                Button("Read the slide") { tutor.browse(course.ref(first)) }.buttonStyle(Pill())
            }
            Button(lesson == EXERCISES ? "Solve them" : fresh ? "Learn it" : "Practise it") { tutor.learnHere(course.ref(first)) }
                .buttonStyle(Pill(primary: tutor.able))
                .disabled(!tutor.able)
                .keyboardShortcut(.return, modifiers: [])
        } else {
            Button("Study") { tutor.study(scope) }
                .buttonStyle(Pill(primary: work && tutor.able))
                .disabled(!work || !tutor.able)
                .keyboardShortcut(.return, modifiers: [])
        }
    }
}

struct MapScroll: UIViewRepresentable {
    let map: CorpusMap
    @Binding var pick: MapPick
    let lesson: (String, String) -> String?
    let held: (String, CGPoint) -> Void

    func makeCoordinator() -> MapBoard { MapBoard() }

    func makeUIView(context: Context) -> UIView {
        let board = context.coordinator
        board.changed = { new in
            withAnimation(.easeOut(duration: 0.2)) { pick = new }
        }
        board.lesson = lesson
        board.held = held
        board.set(map)
        return board.root
    }

    func updateUIView(_ view: UIView, context: Context) {
        context.coordinator.lesson = lesson
        context.coordinator.held = held
        context.coordinator.set(map)
    }
}

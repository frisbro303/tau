import PencilKit
import SwiftUI

struct SlidePage: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    let concept: Concept
    let book: Bool

    var body: some View {
        GeometryReader { geo in
            let width = min(geo.size.width - 96, 760)
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        let root = Store.tutor.appendingPathComponent(course.folder).path
                        let teach = concept.teach.trimmed
                        let slide = course.slide(concept.lesson)
                        let whole = book || teach.isEmpty || !tutor.begun(course, concept.lesson)
                        if whole {
                            TypstView(source: slide?.text ?? "", root: root, width: width, size: 17)
                        }
                        if !book && !teach.isEmpty {
                            if whole { Divider() }
                            Text(concept.title).font(.system(size: 22, weight: .semibold, design: .serif))
                            TypstView(source: teach, root: root, width: width, size: 17)
                        }
                        if whole, let cites = slide?.cites, !cites.isEmpty {
                            Divider()
                            ForEach(Array(cites.enumerated()), id: \.offset) { _, cite in
                                Text(course.reference(cite)).font(.footnote).foregroundStyle(.secondary)
                            }
                        }
                    }
                    .padding(.vertical, 36)
                    .frame(width: width)
                    .frame(maxWidth: .infinity)
                }
                .id(concept.lesson)
                HStack(spacing: 12) {
                    Button { tutor.page(-1) } label: { Image(systemName: "arrow.left") }
                        .buttonStyle(Pill())
                        .keyboardShortcut(.leftArrow, modifiers: [])
                    if book {
                        Button { tutor.page(1) } label: { Image(systemName: "arrow.right") }
                            .buttonStyle(Pill())
                            .keyboardShortcut(.rightArrow, modifiers: [])
                    }
                    Spacer()
                    if book && tutor.sheet?.browsing == true {
                        Button("Desk") { tutor.desk() }.buttonStyle(Pill(primary: true))
                    } else if book {
                        Button("Back to the sheet") { tutor.on() }
                            .buttonStyle(Pill(primary: true))
                            .keyboardShortcut(.return, modifiers: .command)
                    } else {
                        Button("To the exercises") { tutor.on() }
                            .buttonStyle(Pill(primary: true))
                            .keyboardShortcut(.return, modifiers: .command)
                    }
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 12)
                .background(.ultraThinMaterial)
            }
        }
    }
}

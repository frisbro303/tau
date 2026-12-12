import PencilKit
import SwiftUI

struct StudyView: View {
    @EnvironmentObject var tutor: Tutor

    var body: some View {
        VStack(spacing: 0) {
            TopBar()
            Divider().opacity(0.4)
            Group {
                if let s = tutor.sheet {
                    if s.book != nil, case let (course, concept)? = tutor.shown() {
                        SlidePage(course: course, concept: concept, book: true)
                    } else {
                        switch s.current {
                        case .slide(let folder, let id)?:
                            if let course = tutor.course(folder), let concept = course.concept(id)?.1 {
                                SlidePage(course: course, concept: concept, book: false)
                            }
                        case .card?:
                            if case let (course, concept, card)? = tutor.card() {
                                CardPage(course: course, concept: concept, card: card)
                            }
                        case .feedback(let at)?:
                            if let returned = tutor.feedback(at) {
                                FeedbackPage(returned: returned)
                            } else {
                                Color.clear.onAppear { tutor.on() }
                            }
                        case nil:
                            DonePage()
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .foregroundStyle(Paper.ink)
        .background(
            Button("") { tutor.desk() }.keyboardShortcut(.escape, modifiers: []).opacity(0)
        )
    }
}

struct TopBar: View {
    @EnvironmentObject var tutor: Tutor

    var body: some View {
        HStack(spacing: 14) {
            Button {
                tutor.desk()
            } label: {
                Label("Desk", systemImage: "chevron.left")
            }
            .buttonStyle(Pill())
            Text(title).font(.system(size: 15, weight: .medium)).foregroundStyle(.secondary).lineLimit(1)
            Spacer()
            if let grading = tutor.grading {
                Text(grading).font(.callout).foregroundStyle(.secondary).lineLimit(1)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 10)
    }

    var title: String {
        guard case let (course, concept)? = tutor.shown() else {
            if case .feedback? = tutor.sheet?.current { return "Marked work" }
            return ""
        }
        return "\(course.outline.title) · \(concept.heading)"
    }
}

struct DonePage: View {
    @EnvironmentObject var tutor: Tutor

    var body: some View {
        let scope = tutor.sheet?.scope ?? .all
        VStack(spacing: 18) {
            Text("That's all for now.").font(.system(size: 30, weight: .semibold, design: .serif))
            if !tutor.saved.marking.isEmpty {
                Text("\(tutor.saved.marking.count) still being marked; they'll come back here.").foregroundStyle(.secondary)
            }
            HStack(spacing: 12) {
                if tutor.sheet?.browsing != true, tutor.nextCourse(scope) != nil {
                    Button("Another lesson") { tutor.more() }.buttonStyle(Pill())
                }
                Button("Desk") { tutor.desk() }
                    .buttonStyle(Pill(primary: true))
                    .keyboardShortcut(.return, modifiers: .command)
            }
        }
    }
}

// MARK: settings

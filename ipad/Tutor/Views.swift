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

struct DeskView: View {
    @EnvironmentObject var tutor: Tutor
    @State private var settings = false
    @State private var browsing: Course?
    var body: some View {
        DeskBody(sync: tutor.sync, settings: $settings, browsing: $browsing, writing: $tutor.authoring)
            .sheet(isPresented: $settings) { SettingsView(sync: tutor.sync).environmentObject(tutor) }
            .fullScreenCover(isPresented: $tutor.authoring) { AuthorView(author: tutor.author).environmentObject(tutor) }
            .sheet(item: Binding(get: { browsing.map { Browsed(course: $0) } }, set: { browsing = $0?.course })) { browsed in
                SlidesList(course: browsed.course) { id in
                    browsing = nil
                    tutor.browse(browsed.course.folder, id)
                }
            }
    }
}

struct Browsed: Identifiable {
    let course: Course
    var id: String { course.folder }
}

struct DeskBody: View {
    @EnvironmentObject var tutor: Tutor
    @ObservedObject var sync: Sync
    @Binding var settings: Bool
    @Binding var browsing: Course?
    @Binding var writing: Bool
    @AppStorage("deskView") private var view = "map"

    var body: some View {
        let (due, fit) = tutor.reviews()
        let unread = tutor.unread().count
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                HStack(alignment: .firstTextBaseline) {
                    Text("Tutor").font(.system(size: 40, weight: .bold, design: .serif))
                    Spacer()
                    if sync.paired {
                        Button {
                            Task { await tutor.syncNow() }
                        } label: {
                            Label(sync.running ? "Syncing…" : "Sync", systemImage: "arrow.triangle.2.circlepath")
                        }
                        .buttonStyle(Pill())
                        .disabled(sync.running)
                    }
                    Button { writing = true } label: { Label("Write", systemImage: "square.and.pencil") }.buttonStyle(Pill())
                    Button { settings = true } label: { Image(systemName: "gearshape") }.buttonStyle(Pill())
                }
                today(due: due, fit: fit, unread: unread)
                if !tutor.courses.isEmpty {
                    Picker("View", selection: $view) {
                        Text("Map").tag("map")
                        Text("List").tag("list")
                    }
                    .pickerStyle(.segmented)
                    .frame(width: 220)
                }
                if view == "map" && !tutor.courses.isEmpty {
                    let map = tutor.corpusMap()
                    MapView(map: map)
                        .frame(height: 760)
                    legend(map.tally)
                } else {
                ForEach(groups(), id: \.name) { shelf in
                    if let first = shelf.courses.first, !first.outline.group.isEmpty {
                        GroupRow(name: first.outline.group, courses: shelf.courses, browsing: $browsing)
                    } else {
                        ForEach(shelf.courses, id: \.folder) { course in
                            CourseRow(course: course, browsing: $browsing)
                        }
                    }
                }
                }
                if tutor.courses.isEmpty {
                    Text("No courses yet. Pair with the Mac in Settings and sync, or build the app with courses in it.")
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.horizontal, 48)
            .padding(.vertical, 32)
            .frame(maxWidth: 820)
            .frame(maxWidth: .infinity)
        }
        .foregroundStyle(Paper.ink)
    }

    func legend(_ tally: [Shade: Int]) -> some View {
        let names: [(Shade, String)] = [(.remembered, "remembered"), (.fading, "fading"), (.slipping, "slipping"), (.next, "next"), (.later, "later")]
        return HStack(spacing: 16) {
            ForEach(names, id: \.1) { shade, name in
                HStack(spacing: 6) {
                    if shade.hollow {
                        Circle().stroke(shade.color, lineWidth: 2).frame(width: 10, height: 10)
                    } else {
                        Circle().fill(shade.color).frame(width: 10, height: 10)
                    }
                    Text("\(tally[shade] ?? 0) \(name)").font(.callout).foregroundStyle(.secondary)
                }
                .fixedSize()
            }
            Spacer()
            Text("Tap to zoom · double-tap for all").font(.callout).foregroundStyle(.tertiary).fixedSize()
        }
    }

    struct Shelf {
        let name: String
        var courses: [Course]
    }

    func groups() -> [Shelf] {
        var out: [Shelf] = []
        for course in tutor.courses {
            let key = course.outline.group.isEmpty ? course.folder : course.outline.group
            if let last = out.indices.last, out[last].name == key, !course.outline.group.isEmpty { out[last].courses.append(course) } else { out.append(Shelf(name: key, courses: [course])) }
        }
        return out
    }

    @ViewBuilder
    func today(due: [(folder: String, key: String, seconds: Double)], fit: Int, unread: Int) -> some View {
        let left = max(0, Int((tutor.left() / 60).rounded()))
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Text(fit == 0 ? "Nothing due" : "\(fit) \(fit == 1 ? "review" : "reviews") due")
                    .font(.system(size: 26, weight: .semibold, design: .serif))
                if due.count > fit {
                    Text("· \(due.count - fit) more wait").foregroundStyle(.secondary)
                }
                if unread > 0 {
                    Text("· \(unread) marked to read").foregroundStyle(.secondary)
                }
            }
            HStack(spacing: 12) {
                Button("Study") { tutor.study() }
                    .buttonStyle(Pill(primary: true))
                    .keyboardShortcut(.return, modifiers: [])
                if due.count > fit {
                    Button("Review all \(due.count)") {
                        tutor.study()
                        tutor.moreDue()
                    }
                    .buttonStyle(Pill())
                }
                Spacer()
                HStack(spacing: 6) {
                    Button { tutor.budget(-5) } label: { Image(systemName: "minus") }.buttonStyle(Pill())
                    Text("\(tutor.saved.budget) min a day · \(left) left").monospacedDigit().foregroundStyle(.secondary)
                    Button { tutor.budget(5) } label: { Image(systemName: "plus") }.buttonStyle(Pill())
                }
            }
            if let grading = tutor.grading { Text(grading).font(.callout).foregroundStyle(.secondary) }
            if !tutor.able {
                Text("No Anthropic key: cards are turned over and graded by you. Add one in Settings to have your handwriting marked.")
                    .font(.callout).foregroundStyle(.secondary)
            }
            if let said = sync.said, !sync.running { Text(said).font(.callout).foregroundStyle(.secondary) }
        }
        .padding(22)
        .background(Color.white.opacity(0.7), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color.black.opacity(0.07)))
    }
}

struct CourseRow: View {
    @EnvironmentObject var tutor: Tutor
    let course: Course
    @Binding var browsing: Course?

    var body: some View {
        let seen = course.conceptsSeen
        let total = course.concepts.count
        let next = tutor.nextNew(course).map { course.concepts[$0] }
        let room = tutor.roomFor(course)
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(course.outline.title).font(.system(size: 21, weight: .semibold, design: .serif))
                Spacer()
                Text("\(seen) of \(total)").monospacedDigit().foregroundStyle(.secondary)
            }
            ProgressView(value: Double(seen), total: Double(max(total, 1))).tint(Color.accentColor.opacity(0.7))
            HStack {
                if let next {
                    Text("Next: \(next.heading)").foregroundStyle(.secondary).lineLimit(1)
                } else {
                    Text("All met").foregroundStyle(.secondary)
                }
                Spacer()
                if seen > 0 {
                    Button("Slides") { browsing = course }.buttonStyle(Pill())
                }
                if next != nil {
                    Button(room ? "Learn" : "One more today") { tutor.study(prefer: course.folder, more: !room) }
                        .buttonStyle(Pill(primary: room))
                }
            }
        }
        .padding(18)
        .background(Color.white.opacity(0.55), in: RoundedRectangle(cornerRadius: 12))
    }
}

struct GroupRow: View {
    @EnvironmentObject var tutor: Tutor
    let name: String
    let courses: [Course]
    @Binding var browsing: Course?
    @AppStorage("openGroups") private var open = ""

    var body: some View {
        let seen = courses.map(\.conceptsSeen).reduce(0, +)
        let total = courses.map(\.concepts.count).reduce(0, +)
        let folders = Set(courses.map(\.folder))
        let current = tutor.nextCourse(nil).flatMap { folders.contains($0.folder) ? $0 : nil } ?? courses.first { tutor.nextNew($0) != nil }
        let next = current.flatMap { c in tutor.nextNew(c).map { (c, c.concepts[$0]) } }
        let expanded = open.split(separator: "\n").contains(Substring(name))
        VStack(alignment: .leading, spacing: 10) {
            Button {
                var names = open.split(separator: "\n").map(String.init).filter { $0 != name }
                if !expanded { names.append(name) }
                open = names.joined(separator: "\n")
            } label: {
                HStack(alignment: .firstTextBaseline) {
                    Image(systemName: expanded ? "chevron.down" : "chevron.right").font(.system(size: 15, weight: .semibold)).foregroundStyle(.secondary).frame(width: 18)
                    Text(name).font(.system(size: 21, weight: .semibold, design: .serif)).multilineTextAlignment(.leading)
                    Spacer()
                    Text("\(seen) of \(total) · \(courses.count) parts").monospacedDigit().foregroundStyle(.secondary)
                }
                .foregroundStyle(Paper.ink)
            }
            .buttonStyle(.plain)
            ProgressView(value: Double(seen), total: Double(max(total, 1))).tint(Color.accentColor.opacity(0.7))
            if expanded {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(courses, id: \.folder) { course in
                        CourseRow(course: course, browsing: $browsing)
                    }
                }
                .padding(.top, 4)
            } else {
                HStack {
                    if case let (course, concept)? = next {
                        Text("\(course.outline.title) · next: \(concept.heading)").foregroundStyle(.secondary).lineLimit(1)
                    } else {
                        Text("All met").foregroundStyle(.secondary)
                    }
                    Spacer()
                    if case let (course, _)? = next {
                        let room = tutor.roomFor(course)
                        Button(room ? "Learn" : "One more today") { tutor.study(prefer: course.folder, more: !room) }
                            .buttonStyle(Pill(primary: room))
                    }
                }
            }
        }
        .padding(18)
        .background(Color.white.opacity(0.55), in: RoundedRectangle(cornerRadius: 12))
    }
}

struct SlidesList: View {
    let course: Course
    let open: (String) -> Void

    var body: some View {
        NavigationStack {
            List {
                ForEach(slides(), id: \.id) { concept in
                    Button {
                        open(concept.id)
                    } label: {
                        Text(concept.heading).foregroundStyle(Paper.ink)
                    }
                }
            }
            .navigationTitle(course.outline.title)
        }
    }

    func slides() -> [Concept] {
        var out: [Concept] = []
        let read = Set(course.concepts.filter(course.seen).map(\.lesson))
        for c in course.concepts where read.contains(c.lesson) && out.last?.lesson != c.lesson { out.append(c) }
        return out
    }
}

// MARK: studying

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
            if let s = tutor.sheet {
                Text("\(s.done) done · \(s.queue.count) on the pile").monospacedDigit().font(.callout).foregroundStyle(.secondary)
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
                        TypstView(source: concept.slide, root: Store.tutor.appendingPathComponent(course.folder).path, width: width, size: 17)
                        if !concept.cites.isEmpty {
                            Divider()
                            ForEach(Array(concept.cites.enumerated()), id: \.offset) { _, cite in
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

struct FeedbackPage: View {
    @EnvironmentObject var tutor: Tutor
    let returned: Returned

    var body: some View {
        GeometryReader { geo in
            let width = min(geo.size.width - 96, 820)
            let root = Store.tutor.appendingPathComponent(returned.folder).path
            let verdict = returned.verdict
            let concept = tutor.course(returned.folder)?.concept(conceptOf(returned.key))?.1
            VStack(spacing: 0) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 20) {
                        HStack(alignment: .firstTextBaseline) {
                            Text("Marked: \(concept?.title ?? returned.key)").font(.system(size: 24, weight: .semibold, design: .serif))
                            Spacer()
                            if let score = verdict?.score {
                                Text("\(Int(score.rounded()))")
                                    .font(.custom("Bradley Hand", size: 34).weight(.bold))
                                    .foregroundStyle(Paper.red)
                                    .padding(.horizontal, 12)
                                    .overlay(Ellipse().stroke(Paper.red, lineWidth: 2))
                            }
                        }
                        if let q = returned.card?.q {
                            TypstView(source: q, root: root, width: width, size: 17)
                        }
                        if let error = returned.error {
                            Text("It couldn't be marked: \(error). It'll be asked again.").foregroundStyle(Paper.red)
                        }
                        if !returned.pictures.isEmpty {
                            VStack(spacing: 0) {
                                ForEach(returned.pictures, id: \.file) { picture in
                                    MarkedPicture(picture: picture, marks: verdict?.marks ?? [])
                                }
                            }
                            .frame(width: width)
                        }
                        if let transcript = verdict?.transcript, !transcript.isEmpty {
                            section("READ AS")
                            TypstView(source: "#set par(spacing: 0.7em)\n" + transcript.split(separator: "\n", omittingEmptySubsequences: true).joined(separator: "\n\n"), root: root, width: width, size: 16)
                        }
                        if let verdict, returned.pictures.isEmpty == false {
                            let said = [verdict.verdict, verdict.feedback].filter { !$0.isEmpty }.joined(separator: "\n\n")
                            if !said.isEmpty {
                                section("THE GRADER")
                                TypstView(source: said, root: root, width: width, size: 17)
                            }
                            let notes = verdict.marks.filter { !$0.note.isEmpty }.map { "- \($0.ok ? "✓" : "✗") line \($0.line): \($0.note)" }.joined(separator: "\n")
                            if !notes.isEmpty { TypstView(source: notes, root: root, width: width, size: 15) }
                        } else if let feedback = verdict?.feedback, !feedback.isEmpty {
                            section("THE GRADER")
                            TypstView(source: feedback, root: root, width: width, size: 16)
                        }
                        if let a = returned.card?.a, !a.trimmed.isEmpty {
                            section("A MODEL ANSWER")
                            TypstView(source: a, root: root, width: width, size: 16)
                        }
                    }
                    .padding(.vertical, 32)
                    .frame(width: width)
                    .frame(maxWidth: .infinity)
                }
                HStack {
                    Spacer()
                    Button("Go on") { tutor.on() }
                        .buttonStyle(Pill(primary: true))
                        .keyboardShortcut(.return, modifiers: .command)
                }
                .padding(.horizontal, 24)
                .padding(.vertical, 12)
                .background(.ultraThinMaterial)
            }
        }
    }

    func section(_ title: String) -> some View {
        Text(title).font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary).padding(.top, 6)
    }
}

struct DonePage: View {
    @EnvironmentObject var tutor: Tutor

    var body: some View {
        let (due, fit) = tutor.reviews()
        VStack(spacing: 18) {
            Text("That's all for now.").font(.system(size: 30, weight: .semibold, design: .serif))
            if !tutor.saved.marking.isEmpty {
                Text("\(tutor.saved.marking.count) still being marked; they'll come back here.").foregroundStyle(.secondary)
            }
            HStack(spacing: 12) {
                if due.count > fit {
                    Button("Review the \(due.count - fit) waiting") { tutor.moreDue() }.buttonStyle(Pill())
                }
                if tutor.nextCourse(tutor.sheet?.course) != nil {
                    Button("One more concept") { tutor.more() }.buttonStyle(Pill())
                }
                Button("Desk") { tutor.desk() }
                    .buttonStyle(Pill(primary: true))
                    .keyboardShortcut(.return, modifiers: .command)
            }
        }
    }
}

// MARK: settings

struct SettingsView: View {
    @EnvironmentObject var tutor: Tutor
    @ObservedObject var sync: Sync
    @Environment(\.dismiss) var dismiss
    @State private var key = ""
    @State private var model = ""
    @State private var code = ""
    @State private var address = ""
    @State private var service = ""

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    SecureField("sk-ant-…", text: $key)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("Model", text: $model)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } header: {
                    Text("Marking")
                } footer: {
                    Text("Claude reads your handwriting, writes it out in Typst, and marks it in red, as on the Mac; it also writes each review's question. The key stays in this iPad's keychain. Without one, cards are turned over and you grade yourself.")
                }
                Section {
                    if sync.found.isEmpty {
                        Text("Looking for a Mac running tutor-sync…").foregroundStyle(.secondary)
                    }
                    ForEach(sync.found) { mac in
                        Button {
                            service = mac.name
                        } label: {
                            HStack {
                                Text(mac.name).foregroundStyle(Paper.ink)
                                Spacer()
                                if service == mac.name { Image(systemName: "checkmark") }
                            }
                        }
                    }
                    TextField("Or its address (host or host:port)", text: $address)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("Code", text: $code)
                        .textInputAutocapitalization(.characters)
                        .autocorrectionDisabled()
                        .font(.system(.body, design: .monospaced))
                    Button(sync.running ? "Syncing…" : "Save and sync now") {
                        sync.pair(service: service, address: address, code: code)
                        Task { await tutor.syncNow() }
                    }
                    .disabled(sync.running || code.trimmed.isEmpty || (service.isEmpty && address.trimmed.isEmpty))
                    if let said = sync.said { Text(said).font(.callout).foregroundStyle(.secondary) }
                    if let last = sync.last {
                        Text("Last synced \(last.formatted(date: .abbreviated, time: .shortened))").font(.callout).foregroundStyle(.secondary)
                    }
                    if sync.paired {
                        Button("Forget this Mac", role: .destructive) {
                            sync.unpair()
                            (service, address, code) = ("", "", "")
                        }
                    }
                } header: {
                    Text("Sync with the Mac")
                } footer: {
                    Text("On the Mac, `ipad/script/install-sync` runs tutor-sync and prints the code (`tutor-sync code` shows it again). Courses come from the Mac; reviews and answers go both ways and are merged, so either can be used offline.")
                }
                Section("Writing") {
                    Toggle("Draw with a finger too", isOn: Binding(get: { tutor.canvas.fingers }, set: { tutor.canvas.setFingers($0) }))
                    Stepper("\(tutor.saved.budget) minutes a day", value: Binding(get: { tutor.saved.budget }, set: { tutor.saved.budget = $0; tutor.persist() }), in: Tutor.budgets, step: 5)
                }
            }
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        tutor.setKey(key)
                        tutor.setModel(model)
                        if !code.trimmed.isEmpty { sync.pair(service: service, address: address, code: code) }
                        dismiss()
                    }
                }
            }
            .onAppear {
                key = tutor.apiKey
                model = tutor.model
                code = sync.code
                address = sync.address
                service = sync.service
                sync.browse()
            }
        }
    }
}

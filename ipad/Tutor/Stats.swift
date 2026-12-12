import Charts
import SwiftUI

struct DayStat: Identifiable {
    let day: Int64
    let date: Date
    let minutes: Double
    let answered: Int
    var id: Int64 { day }
}

struct CourseStat: Identifiable {
    let folder: String
    let title: String
    let learned: Int
    let total: Int
    let minutes: Double
    let recall: Double?
    let shades: [Shade: Int]
    var id: String { folder }
}

struct Stats {
    var days: [DayStat] = []
    var forecast: [DayStat] = []
    var today = 0.0
    var week = 0.0
    var total = 0.0
    var streak = 0
    var answered = 0
    var recall: Double?
    var dueToday = 0
    var shades: [Shade: Int] = [:]
    var courses: [CourseStat] = []

    static let span: Int64 = 30
    static let ahead: Int64 = 14

    @MainActor
    static func build(_ tutor: Tutor) -> Stats {
        let offset = tutor.offset
        let today = tutor.today
        func date(_ d: Int64) -> Date {
            Date(timeIntervalSince1970: Double(d * DAY + ROLLOVER_HOURS * 3_600_000 - Int64(offset) * 60_000) / 1000)
        }
        var minutes: [Int64: Double] = [:]
        var courseMinutes: [String: Double] = [:]
        var out = Stats()
        for s in tutor.studied {
            let d = day(s.at, offset)
            minutes[d, default: 0] += s.seconds / 60
            out.total += s.seconds / 60
            if d > today - span { courseMinutes[s.folder, default: 0] += s.seconds / 60 }
        }
        var answered: [Int64: Int] = [:]
        var passed = 0
        var asked = 0
        var courseRecall: [String: (Int, Int)] = [:]
        for course in tutor.courses {
            for review in course.reviews where review.via == nil {
                let d = day(review.at, offset)
                answered[d, default: 0] += 1
                guard d > today - span, let rating = review.rating, let state = course.states[review.concept], d > state.firstDay else { continue }
                let ok = rating >= 1.5 ? 1 : 0
                passed += ok
                asked += 1
                let had = courseRecall[course.folder] ?? (0, 0)
                courseRecall[course.folder] = (had.0 + ok, had.1 + 1)
            }
        }
        out.days = ((today - span + 1)...today).map { DayStat(day: $0, date: date($0), minutes: minutes[$0] ?? 0, answered: answered[$0] ?? 0) }
        out.today = minutes[today] ?? 0
        out.week = ((today - 6)...today).map { minutes[$0] ?? 0 }.reduce(0, +)
        out.answered = out.days.map(\.answered).reduce(0, +)
        out.recall = asked > 0 ? Double(passed) / Double(asked) : nil
        func active(_ d: Int64) -> Bool { (minutes[d] ?? 0) >= 1 || (answered[d] ?? 0) > 0 }
        var d = active(today) ? today : today - 1
        while active(d) {
            out.streak += 1
            d -= 1
        }
        var due: [Int64: Int] = [:]
        for course in tutor.courses {
            for concept in course.concepts {
                guard let state = course.states[concept.id] else { continue }
                due[max(state.dueDay, today), default: 0] += 1
            }
        }
        out.dueToday = due[today] ?? 0
        out.forecast = (today..<(today + ahead)).map { DayStat(day: $0, date: date($0), minutes: 0, answered: due[$0] ?? 0) }
        let map = tutor.corpusMap()
        out.shades = map.tally
        out.courses = tutor.courses.map { course in
            var shades: [Shade: Int] = [:]
            for dot in map.dots where dot.folder == course.folder { shades[dot.shade, default: 0] += 1 }
            let r = courseRecall[course.folder]
            return CourseStat(folder: course.folder, title: course.outline.title, learned: course.conceptsSeen, total: course.concepts.count,
                              minutes: courseMinutes[course.folder] ?? 0, recall: r.map { Double($0.0) / Double(max($0.1, 1)) }, shades: shades)
        }
        return out
    }
}

func duration(_ minutes: Double) -> String {
    let m = Int(minutes.rounded())
    if m < 60 { return "\(m) min" }
    return m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min"
}

struct StatsView: View {
    @EnvironmentObject var tutor: Tutor
    @Environment(\.dismiss) var dismiss

    static let shades: [(Shade, String)] = [(.remembered, "Remembered"), (.fading, "Fading"), (.slipping, "Slipping"), (.next, "Next"), (.later, "Later")]

    var body: some View {
        let stats = Stats.build(tutor)
        ZStack {
            Paper.paper.ignoresSafeArea()
            ScrollView {
                VStack(alignment: .leading, spacing: 28) {
                    HStack(alignment: .firstTextBaseline) {
                        Text("Stats").font(.system(size: 40, weight: .bold, design: .serif))
                        Spacer()
                        Button("Done") { dismiss() }
                            .buttonStyle(Pill(primary: true))
                            .keyboardShortcut(.escape, modifiers: [])
                    }
                    tiles(stats)
                    panel("Time studied, the last 30 days") {
                        Chart(stats.days) { d in
                            BarMark(x: .value("Day", d.date, unit: .day), y: .value("Minutes", d.minutes))
                                .foregroundStyle(Color.accentColor)
                        }
                        .chartYAxisLabel("minutes")
                        .chartXAxis { AxisMarks(values: .stride(by: .day, count: 7)) { _ in AxisGridLine(); AxisValueLabel(format: .dateTime.day().month(.abbreviated)) } }
                        .frame(height: 180)
                    }
                    HStack(alignment: .top, spacing: 20) {
                        panel("Cards answered") {
                            Chart(stats.days) { d in
                                BarMark(x: .value("Day", d.date, unit: .day), y: .value("Cards", d.answered))
                                    .foregroundStyle(Shade.remembered.color)
                            }
                            .chartXAxis { AxisMarks(values: .stride(by: .day, count: 7)) { _ in AxisGridLine(); AxisValueLabel(format: .dateTime.day().month(.abbreviated)) } }
                            .frame(height: 160)
                        }
                        panel("Coming due, the next two weeks") {
                            Chart(stats.forecast) { d in
                                BarMark(x: .value("Day", d.date, unit: .day), y: .value("Concepts", d.answered))
                                    .foregroundStyle(Shade.fading.color)
                            }
                            .chartXAxis { AxisMarks(values: .stride(by: .day, count: 3)) { _ in AxisGridLine(); AxisValueLabel(format: .dateTime.weekday(.abbreviated)) } }
                            .frame(height: 160)
                        }
                    }
                    panel("Memory") {
                        VStack(alignment: .leading, spacing: 10) {
                            ShadeBar(shades: stats.shades, height: 14)
                            HStack(spacing: 18) {
                                ForEach(StatsView.shades, id: \.1) { shade, name in
                                    HStack(spacing: 6) {
                                        Circle().fill(shade.hollow ? shade.color.opacity(0.3) : shade.color).frame(width: 9, height: 9)
                                        Text("\(stats.shades[shade] ?? 0) \(name.lowercased())").font(.callout).foregroundStyle(.secondary)
                                    }
                                    .fixedSize()
                                }
                            }
                        }
                    }
                    panel("Courses") { courses(stats) }
                }
                .padding(.horizontal, 48)
                .padding(.vertical, 28)
                .frame(maxWidth: 980)
                .frame(maxWidth: .infinity)
            }
        }
        .foregroundStyle(Paper.ink)
        .preferredColorScheme(.light)
    }

    func tiles(_ stats: Stats) -> some View {
        let items: [(String, String)] = [
            (duration(stats.today), "today"),
            (duration(stats.week), "the last 7 days"),
            ("\(stats.streak) \(stats.streak == 1 ? "day" : "days")", "in a row"),
            ("\(stats.answered)", "cards in 30 days"),
            (stats.recall.map { "\(Int(($0 * 100).rounded()))%" } ?? "–", "recalled in 30 days"),
            ("\(stats.dueToday)", "due today"),
        ]
        return HStack(spacing: 12) {
            ForEach(items, id: \.1) { value, caption in
                VStack(alignment: .leading, spacing: 4) {
                    Text(value).font(.system(size: 24, weight: .semibold, design: .serif)).lineLimit(1).minimumScaleFactor(0.6)
                    Text(caption).font(.callout).foregroundStyle(.secondary).lineLimit(1).minimumScaleFactor(0.8)
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(Color.white.opacity(0.7), in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color.black.opacity(0.07)))
            }
        }
    }

    func courses(_ stats: Stats) -> some View {
        Grid(alignment: .leading, horizontalSpacing: 18, verticalSpacing: 12) {
            GridRow {
                Text("")
                Text("Learned")
                Text("Memory")
                Text("Time, 30 days")
                Text("Recalled")
            }
            .font(.system(size: 12, weight: .semibold))
            .foregroundStyle(.secondary)
            ForEach(stats.courses) { c in
                GridRow {
                    Text(c.title).font(.system(size: 16, design: .serif)).lineLimit(2)
                    Text("\(c.learned) of \(c.total)").monospacedDigit()
                    ShadeBar(shades: c.shades, height: 10).frame(width: 180)
                    Text(c.minutes >= 0.5 ? duration(c.minutes) : "–").monospacedDigit()
                    Text(c.recall.map { "\(Int(($0 * 100).rounded()))%" } ?? "–").monospacedDigit()
                }
                .font(.callout)
            }
        }
    }

    func panel<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title.uppercased()).font(.system(size: 12, weight: .semibold)).foregroundStyle(.secondary)
            content()
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.white.opacity(0.7), in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(Color.black.opacity(0.07)))
    }
}

struct ShadeBar: View {
    let shades: [Shade: Int]
    let height: CGFloat

    var body: some View {
        let total = max(StatsView.shades.map { shades[$0.0] ?? 0 }.reduce(0, +), 1)
        GeometryReader { geo in
            HStack(spacing: 0) {
                ForEach(StatsView.shades, id: \.1) { shade, _ in
                    let n = shades[shade] ?? 0
                    if n > 0 {
                        Rectangle()
                            .fill(shade.hollow ? shade.color.opacity(0.3) : shade.color)
                            .frame(width: geo.size.width * CGFloat(n) / CGFloat(total))
                    }
                }
            }
        }
        .frame(height: height)
        .clipShape(Capsule())
        .background(Color.black.opacity(0.05), in: Capsule())
    }
}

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

struct Compared: Identifiable {
    let at: Int64
    let title: String
    let claude: Double
    let local: Double
    let seconds: Double
    var id: Int64 { at }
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
    var compared: [Compared] = []
    var localFailed = 0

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
        for (at, mark) in tutor.saved.localMarks {
            guard let at = Int64(at), let course = tutor.course(mark.folder) else { continue }
            guard let local = mark.verdict?.score else {
                out.localFailed += 1
                continue
            }
            let claude = course.attempts.first { $0.at == at && $0.card == mark.key }?.score ?? tutor.saved.returned.first { $0.at == at }?.verdict?.score
            guard let claude else { continue }
            let title = course.concept(conceptOf(mark.key))?.1.title ?? mark.key
            out.compared.append(Compared(at: at, title: title, claude: claude, local: local, seconds: mark.seconds))
        }
        out.compared.sort { $0.at > $1.at }
        return out
    }
}

func duration(_ minutes: Double) -> String {
    let m = Int(minutes.rounded())
    if m < 60 { return "\(m) min" }
    return m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min"
}

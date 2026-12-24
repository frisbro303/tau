import Charts
import SwiftUI

struct StatsView: View {
    @EnvironmentObject var tutor: Tutor
    @Environment(\.dismiss) var dismiss
    @State private var open: Set<String> = []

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
                        panel("Fading, the next two weeks") {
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
            ("\(stats.dueToday)", "faded"),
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
            ForEach(Array(stats.courses.enumerated()), id: \.element.id) { at, c in
                if !c.group.isEmpty, at == 0 || stats.courses[at - 1].group != c.group {
                    groupRow(stats.courses.filter { $0.group == c.group }, first: at == 0)
                }
                if c.group.isEmpty || open.contains(c.group) {
                GridRow {
                    Text(c.title).font(.system(size: 16, design: .serif)).lineLimit(2)
                        .padding(.leading, c.group.isEmpty ? 0 : 16)
                    Text("\(c.learned) of \(c.total)").monospacedDigit()
                    ShadeBar(shades: c.shades, height: 10).frame(width: 180)
                    Text(c.minutes >= 0.5 ? duration(c.minutes) : "–").monospacedDigit()
                    Text(c.recall.map { "\(Int(($0 * 100).rounded()))%" } ?? "–").monospacedDigit()
                }
                .font(.callout)
                }
            }
        }
    }

    func groupRow(_ list: [CourseStat], first: Bool) -> some View {
        let group = list[0].group
        let shown = open.contains(group)
        var shades: [Shade: Int] = [:]
        for c in list { for (shade, n) in c.shades { shades[shade, default: 0] += n } }
        let minutes = list.map(\.minutes).reduce(0, +)
        return GridRow {
            HStack(spacing: 6) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .rotationEffect(.degrees(shown ? 90 : 0))
                Text(group).font(.system(size: 16, weight: .semibold, design: .serif)).lineLimit(2)
                Text("\(list.count)").font(.callout).foregroundStyle(.tertiary)
            }
            Text("\(list.map(\.learned).reduce(0, +)) of \(list.map(\.total).reduce(0, +))").monospacedDigit()
            ShadeBar(shades: shades, height: 10).frame(width: 180)
            Text(minutes >= 0.5 ? duration(minutes) : "–").monospacedDigit()
            Text("")
        }
        .font(.callout)
        .padding(.top, first ? 0 : 4)
        .contentShape(Rectangle())
        .onTapGesture {
            withAnimation(.easeOut(duration: 0.2)) {
                if shown { open.remove(group) } else { open.insert(group) }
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

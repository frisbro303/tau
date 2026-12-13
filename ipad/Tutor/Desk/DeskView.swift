import PencilKit
import SwiftUI

struct DeskView: View {
    @EnvironmentObject var tutor: Tutor
    @State private var settings = false
    @State private var stats = false

    var body: some View {
        DeskBody(settings: $settings, stats: $stats, writing: $tutor.authoring)
            .sheet(isPresented: $settings) { SettingsView().environmentObject(tutor) }
            .fullScreenCover(isPresented: $stats) { StatsView().environmentObject(tutor) }
            .fullScreenCover(isPresented: $tutor.authoring) { AuthorView(author: tutor.author).environmentObject(tutor) }
    }
}

struct DeskBody: View {
    @EnvironmentObject var tutor: Tutor
    @Binding var settings: Bool
    @Binding var stats: Bool
    @Binding var writing: Bool

    var body: some View {
        let unread = tutor.unread().count
        VStack(alignment: .leading, spacing: 24) {
                HStack(alignment: .firstTextBaseline) {
                    Text("Tutor").font(.system(size: 40, weight: .bold, design: .serif))
                    Spacer()
                    Button { stats = true } label: { Label("Stats", systemImage: "chart.bar") }.buttonStyle(Pill())
                    Button { writing = true } label: { Label("Write", systemImage: "square.and.pencil") }.buttonStyle(Pill())
                    Button { settings = true } label: { Image(systemName: "gearshape") }.buttonStyle(Pill())
                }
                status(unread: unread)
                if !tutor.courses.isEmpty {
                    let map = tutor.corpusMap()
                    MapView(map: map)
                        .frame(maxHeight: .infinity)
                    legend()
                }
                if tutor.courses.isEmpty {
                    Text("No courses yet. Write one with Write.")
                        .foregroundStyle(.secondary)
                    Spacer()
                }
        }
        .padding(.horizontal, 48)
        .padding(.vertical, 28)
        .frame(maxWidth: 980)
        .frame(maxWidth: .infinity)
        .foregroundStyle(Paper.ink)
    }

    func legend() -> some View {
        let names: [(Shade, String)] = [(.remembered, "remembered"), (.fading, "fading"), (.slipping, "slipping"), (.next, "next"), (.later, "later")]
        return HStack(spacing: 16) {
            ForEach(names, id: \.1) { shade, name in
                HStack(spacing: 6) {
                    if shade.hollow {
                        Circle().stroke(shade.color, lineWidth: 2).frame(width: 10, height: 10)
                    } else {
                        Circle().fill(shade.color).frame(width: 10, height: 10)
                    }
                    Text(name).font(.callout).foregroundStyle(.secondary)
                }
                .fixedSize()
            }
            Spacer()
            Text("Tap to zoom in, double-tap to see it all").font(.callout).foregroundStyle(.tertiary)
        }
    }

    @ViewBuilder
    func status(unread: Int) -> some View {
        let faded = tutor.faded(.all).count
        let lines = [
            unread > 0 ? "\(unread) marked to read" : nil,
            tutor.courses.isEmpty ? nil : faded > 0 ? "\(faded) \(faded == 1 ? "concept has" : "concepts have") faded" : "Everything's fresh",
            tutor.able ? nil : "No Anthropic key: add one in Settings to study.",
        ].compactMap { $0 }
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                ForEach(lines, id: \.self) { Text($0).font(.callout).foregroundStyle(.secondary) }
            }
        }
    }
}

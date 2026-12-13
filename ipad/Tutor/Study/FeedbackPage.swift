import PencilKit
import SwiftUI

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

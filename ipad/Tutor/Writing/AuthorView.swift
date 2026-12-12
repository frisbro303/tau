import SwiftUI

struct AuthorView: View {
    @EnvironmentObject var tutor: Tutor
    @ObservedObject var author: Author
    @Environment(\.dismiss) private var dismiss
    @State private var draft = ""
    @State private var clearing = false
    @FocusState private var focused: Bool

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Button { dismiss() } label: { Label("Desk", systemImage: "chevron.left") }.buttonStyle(Pill())
                Text("Write a course").font(.system(size: 22, weight: .semibold, design: .serif))
                Spacer()
                Button("New chat") { clearing = true }
                    .buttonStyle(Pill())
                    .disabled(author.busy || author.lines.isEmpty)
            }
            .padding(.horizontal, 24)
            .padding(.vertical, 12)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 14) {
                        if author.lines.isEmpty { intro }
                        ForEach(author.lines) { line in row(line) }
                        if author.busy {
                            HStack(spacing: 10) {
                                ProgressView()
                                Text(author.doing ?? "Working…").foregroundStyle(.secondary).lineLimit(1)
                            }
                            .padding(.top, 4)
                        }
                        Color.clear.frame(height: 1).id("end")
                    }
                    .padding(.horizontal, 48)
                    .padding(.vertical, 24)
                    .frame(maxWidth: 860, alignment: .leading)
                    .frame(maxWidth: .infinity)
                }
                .scrollDismissesKeyboard(.interactively)
                .onChange(of: author.lines) { _, _ in withAnimation { proxy.scrollTo("end", anchor: .bottom) } }
                .onChange(of: author.busy) { _, _ in withAnimation { proxy.scrollTo("end", anchor: .bottom) } }
                .onAppear { proxy.scrollTo("end", anchor: .bottom) }
            }
            Divider()
            if !tutor.able {
                Text("Add an Anthropic API key in Settings to write courses.")
                    .foregroundStyle(.secondary)
                    .padding(.top, 10)
            }
            HStack(alignment: .bottom, spacing: 12) {
                TextField("A course on …, or a change to one", text: $draft, axis: .vertical)
                    .lineLimit(1...8)
                    .font(.system(size: 17))
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(Color.black.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
                    .focused($focused)
                if author.busy {
                    Button("Stop") { author.stop() }.buttonStyle(Pill())
                } else {
                    Button("Send") { send() }
                        .buttonStyle(Pill(primary: true))
                        .disabled(draft.trimmed.isEmpty || !tutor.able)
                        .keyboardShortcut(.return, modifiers: .command)
                }
            }
            .padding(.horizontal, 48)
            .padding(.vertical, 14)
            .frame(maxWidth: 860)
            .frame(maxWidth: .infinity)
        }
        .background(Paper.paper.ignoresSafeArea())
        .foregroundStyle(Paper.ink)
        .confirmationDialog("Start a new chat? This one is forgotten; the courses it wrote stay.", isPresented: $clearing, titleVisibility: .visible) {
            Button("New chat", role: .destructive) { author.clear() }
        }
        .onAppear { author.resume() }
    }

    func send() {
        author.send(draft)
        draft = ""
    }

    var intro: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Claude writes courses here as tau does on the Mac: it finds sources, outlines the course for you to accept or change, then writes the slides and cards and checks that they typeset.")
            Text("Ask for “a course on Lebesgue integration from the Stanford notes”, “add a slide on Fubini to bobrowski-1-preliminaries”, or “this card is confusing: …”.")
                .foregroundStyle(.secondary)
        }
        .font(.system(size: 17))
    }

    @ViewBuilder
    func row(_ line: ChatLine) -> some View {
        switch line.kind {
        case .user:
            HStack {
                Spacer(minLength: 80)
                Text(line.text)
                    .font(.system(size: 17))
                    .padding(.horizontal, 14)
                    .padding(.vertical, 10)
                    .background(Color.accentColor.opacity(0.12), in: RoundedRectangle(cornerRadius: 14))
                    .textSelection(.enabled)
            }
        case .claude:
            Text(AuthorView.markdown(line.text))
                .font(.system(size: 17, design: .serif))
                .lineSpacing(3)
                .textSelection(.enabled)
        case .tool:
            Label(line.text, systemImage: "gearshape.2")
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        case .error:
            Label(line.text, systemImage: "exclamationmark.triangle")
                .font(.callout)
                .foregroundStyle(Color(red: 0.75, green: 0.22, blue: 0.17))
        }
    }

    static func markdown(_ text: String) -> AttributedString {
        (try? AttributedString(markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(text)
    }
}

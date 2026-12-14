import PencilKit
import SwiftUI

struct SettingsView: View {
    @EnvironmentObject var tutor: Tutor
    @Environment(\.dismiss) var dismiss
    @State private var key = ""
    @State private var model = ""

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
                    Text("Claude reads your handwriting, writes it out in Typst, and marks it in red; it also writes each review's question. The key stays in this iPad's keychain. Tutor needs one to study.")
                }
                Section {
                    Picker("Review when recall drops below", selection: Binding(get: { tutor.retention }, set: { tutor.setRetention($0) })) {
                        ForEach(Fsrs.retentions, id: \.self) { r in Text("\(Int((r * 100).rounded()))%").tag(r) }
                    }
                    Stepper("\(tutor.ratio) \(tutor.ratio == 1 ? "review" : "reviews") to one new concept", value: Binding(get: { tutor.ratio }, set: { tutor.setRatio($0) }), in: 1...10)
                } header: {
                    Text("Studying")
                } footer: {
                    Text("A concept has faded when its chance of being recalled drops below the level set here; 85% suits problems, which take longer than flashcards and practise more than one idea at once. Lower means fewer reviews and more forgotten. Reviews come from concepts that have faded, least remembered first. When nothing has faded, Tutor says so, and new concepts are there if you want them.")
                }
                Section("Writing") {
                    Toggle("Draw with a finger too", isOn: Binding(get: { tutor.canvas.fingers }, set: { tutor.canvas.setFingers($0) }))
                }
            }
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        tutor.setKey(key)
                        tutor.setModel(model)
                        dismiss()
                    }
                }
            }
            .onAppear {
                key = tutor.apiKey
                model = tutor.model
            }
        }
    }
}

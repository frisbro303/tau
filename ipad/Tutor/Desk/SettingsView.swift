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
                    Text("Claude reads your handwriting, writes it out in Typst, and marks it in red; it also writes each review's question. The key stays in this iPad's keychain. Without one, cards are turned over and you grade yourself.")
                }
                Section {
                    Toggle("Also mark on this iPad", isOn: Binding(get: { tutor.localOn }, set: { tutor.setLocal($0) }))
                    if let state = tutor.localState { Text(state).font(.callout).foregroundStyle(.secondary) }
                } header: {
                    Text("On-device marking (trial)")
                } footer: {
                    Text("Each answer is also marked by \(LocalModel.name), running on this iPad, beside Claude's mark, for comparison; only Claude's mark schedules reviews. The model (about 3 GB) is downloaded from Hugging Face the first time it's needed, and marks while the app is open.")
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

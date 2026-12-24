import PencilKit
import SwiftUI

struct SettingsView: View {
    @EnvironmentObject var tutor: Tutor
    @Environment(\.dismiss) var dismiss
    @State private var key = ""
    @State private var model = ""
    @State private var removed: [(folder: String, title: String)] = []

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
                    Text("Claude reads your handwriting, writes it out in Typst, and marks it in red. The key stays in this iPad's keychain. Tutor needs one to study.")
                }
                Section {
                    Picker("Review when recall drops below", selection: Binding(get: { tutor.retention }, set: { tutor.setRetention($0) })) {
                        ForEach(Fsrs.retentions, id: \.self) { r in Text("\(Int((r * 100).rounded()))%").tag(r) }
                    }
                } header: {
                    Text("Studying")
                } footer: {
                    Text("A concept has faded when its chance of being recalled drops below the level set here; 75% suits problems, which take longer than flashcards and practise more than one idea at once. Lower means fewer reviews and more forgotten. A sitting takes turns: a new concept, then a faded one (least remembered first), and so on.")
                }
                Section("Writing") {
                    Toggle("Draw with a finger too", isOn: Binding(get: { tutor.canvas.fingers }, set: { tutor.canvas.setFingers($0) }))
                }
                Section {
                    if removed.isEmpty {
                        Text("None").foregroundStyle(.secondary)
                    }
                    ForEach(removed, id: \.folder) { course in
                        HStack {
                            Text(course.title)
                            Spacer()
                            Button("Restore") {
                                tutor.restoreCourse(course.folder)
                                removed = tutor.removedCourses()
                            }
                        }
                    }
                } header: {
                    Text("Removed courses")
                } footer: {
                    Text("Hold a course in the corpus to remove it. Its answers and reviews are kept, and come back with it.")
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
                removed = tutor.removedCourses()
            }
        }
    }
}

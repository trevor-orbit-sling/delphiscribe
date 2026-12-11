import SwiftUI

struct SettingsView: View {
    @ObservedObject var model: ModelSettings
    let choose: () -> Void
    let permissions: () -> Void

    var body: some View {
        Form {
            Section("Speech model") {
                VStack(alignment: .leading, spacing: 8) {
                    Text("Parakeet Unified English").font(.headline)
                    Text("Live English · 477 MB").foregroundStyle(.secondary)
                    modelState
                    HStack {
                        switch model.state {
                        case .missing, .cancelled: Button("Download") { model.install() }
                        case .failed: Button("Retry download") { model.install() }
                        case .downloading, .verifying: Button("Cancel") { model.cancel() }
                        default: EmptyView()
                        }
                        Button("Choose local file…", action: choose).disabled(model.busy)
                    }
                }.padding(.vertical, 4)
            }
            Section("Recording") {
                LabeledContent("Dictation shortcut", value: "Hold F8")
                LabeledContent("Status") { Text(model.engineStatus) }
                Button("Set up permissions…", action: permissions)
                Picker("Recording colour", selection: $model.color) {
                    ForEach(RimColor.allCases, id: \.rawValue) { Text($0.rawValue).tag($0) }
                }
                Toggle("Voice particles", isOn: $model.particles)
                Toggle("Recording sounds", isOn: $model.sounds)
            }
        }
        .formStyle(.grouped)
        .frame(minWidth: 440, idealWidth: 485, minHeight: 430, idealHeight: 470)
    }

    @ViewBuilder private var modelState: some View {
        switch model.state {
        case .downloaded: Label("Downloaded", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
        case .local(let name): Text("Local file · " + name).lineLimit(2)
        case .checking: Text("Checking installed model…")
        case .missing: Text("Download Live English to dictate offline.")
        case .cancelled: Text("Download cancelled.")
        case .failed(let message): Label(message, systemImage: "exclamationmark.circle")
        case .downloading(let percent):
            ProgressView(value: Double(percent), total: 100) {
                Text(percent == 0 ? "Connecting…" : "Downloading · \(percent)% of 477 MB")
            }
        case .verifying: ProgressView("Verifying download…").controlSize(.small)
        }
    }
}

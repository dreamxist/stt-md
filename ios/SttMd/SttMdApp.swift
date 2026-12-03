import AppIntents
import SwiftUI

@main
struct SttMdApp: App {
    @Environment(\.scenePhase) private var scenePhase
    private let model: AppModel

    init() {
        // Before any scene: the Action button can launch the app with no
        // window at all, and the intent needs the model to be there.
        Trace.log("launch")
        model = AppModel.shared
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environment(model)
                .onChange(of: scenePhase) { _, phase in
                    Trace.log("scene: \(phase)")
                    guard phase == .active else { return }
                    model.processor.kick()
                    Task { await model.syncVault() }
                }
        }
    }
}

struct RootView: View {
    enum Pane: Hashable {
        case inicio, notas, ajustes
    }

    @State private var pane = Pane.inicio

    var body: some View {
        TabView(selection: $pane) {
            Tab("Inicio", systemImage: "waveform", value: Pane.inicio) {
                HomeView { pane = .ajustes }
            }
            Tab("Notas", systemImage: "text.alignleft", value: Pane.notas) {
                NotesView()
            }
            Tab("Ajustes", systemImage: "slider.horizontal.3", value: Pane.ajustes) {
                SettingsView()
            }
        }
        .tint(Color.texto)
        .font(.sans(15))
    }
}

/// The same action for Siri, Spotlight and the Shortcuts app: another way to
/// put it on the Action button.
struct SttMdShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: ToggleRecordingIntent(),
            phrases: ["Grabar reunión con \(.applicationName)", "Detener reunión en \(.applicationName)"],
            shortTitle: "Grabar reunión",
            systemImageName: "waveform"
        )
    }
}

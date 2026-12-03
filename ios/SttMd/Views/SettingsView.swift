import SwiftUI

/// The window's "Configuración", plus what only the phone needs: the
/// repository the notes go to.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL

    @State private var geminiKey = ""
    @State private var githubToken = ""
    @State private var connection: String?
    @State private var keychainError: String?
    @State private var checking = false
    @State private var micGranted = Recorder.hasPermission
    @State private var recordingsSize = 0

    var body: some View {
        @Bindable var settings = model.settings
        VStack(spacing: 0) {
            Cabecera(titulo: "Ajustes")
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    Grupo(titulo: "Botón de acción") {
                        Fila(
                            titulo: "Grabar sin abrir la app",
                            detalle: "En Ajustes del iPhone → Botón de acción → Controles, elige «Grabar reunión» de stt-md. Un toque empieza y otro detiene."
                        )
                    }

                    Grupo(titulo: "Permisos") {
                        Fila(titulo: "Micrófono", detalle: micGranted ? "Concedido" : "Sin permiso: no se puede grabar") {
                            if !micGranted {
                                Button(Recorder.permissionUndetermined ? "Permitir" : "Abrir Ajustes") { askForMicrophone() }
                                    .buttonStyle(BotonChico())
                            }
                        }
                    }

                    Grupo(titulo: "Transcripción") {
                        Fila(titulo: "Modelo de Whisper", detalle: modelStatus) {
                            if !Transcriber.isDownloaded(settings.whisperModel) {
                                Button("Descargar") { model.processor.prepareModel() }
                                    .buttonStyle(BotonChico())
                                    .disabled(model.processor.isRunning)
                            }
                        }
                        Campo(
                            titulo: "Variante",
                            ayuda: "large-v3-v20240930_626MB es el turbo que recomienda WhisperKit para iPhone. tiny o base sirven para probar.",
                            texto: $settings.whisperModel
                        )
                        Campo(titulo: "Idioma", ayuda: "Código de dos letras, o auto.", texto: $settings.language)
                        Campo(
                            titulo: "Vocabulario",
                            ayuda: "Nombres propios y términos que Whisper debe escribir bien. Opcional.",
                            placeholder: "Reunión de trabajo. Nombres: …",
                            texto: $settings.whisperPrompt,
                            lineas: 2
                        )
                    }

                    Grupo(titulo: "Resumen") {
                        Fila(titulo: "API key de Gemini", detalle: settings.hasGeminiKey ? "Guardada en el Llavero" : "Sin ella la reunión queda transcrita, a la espera") {
                            if settings.hasGeminiKey {
                                Button("Quitar") { settings.setGeminiKey(nil) }.buttonStyle(BotonChico())
                            } else if !geminiKey.isEmpty {
                                Button("Guardar") { saveGeminiKey() }.buttonStyle(BotonChico())
                            }
                        }
                        if !settings.hasGeminiKey {
                            Campo(titulo: "Pegar la key", placeholder: "AIza…", texto: $geminiKey, secreto: true)
                                .onSubmit { saveGeminiKey() }
                        }
                        Campo(titulo: "Modelo", texto: $settings.geminiModel)
                    }

                    Grupo(titulo: "GitHub") {
                        Campo(
                            titulo: "Repositorio del vault",
                            ayuda: "Donde vive tu vault. La nota se agrega con un commit y el Mac la recibe en su próximo pull.",
                            placeholder: "usuario/repositorio",
                            texto: $settings.repository
                        )
                        Fila(titulo: "Token", detalle: settings.hasGithubToken ? "Guardado en el Llavero" : keychainError ?? "Con permiso de lectura y escritura sobre el contenido de ese repositorio") {
                            if settings.hasGithubToken {
                                Button("Quitar") { settings.setGithubToken(nil) }.buttonStyle(BotonChico())
                            } else if !githubToken.isEmpty {
                                Button("Guardar") { saveGithubToken() }.buttonStyle(BotonChico())
                            }
                        }
                        if !settings.hasGithubToken {
                            Campo(titulo: "Pegar el token", placeholder: "github_pat_… o ghp_…", texto: $githubToken, secreto: true)
                                .onSubmit { saveGithubToken() }
                        }
                        Campo(
                            titulo: "Carpeta de reuniones",
                            ayuda: "Igual que meetings_dir en el Mac. Acepta {year}, {month}, {week} y {date}.",
                            texto: $settings.meetingsDir
                        )
                        Campo(titulo: "Carpeta de áreas", ayuda: "Igual que areas_dir en el Mac. Vacía, la nota no lleva área.", placeholder: "areas", texto: $settings.areasDir)
                        Campo(titulo: "Rama", ayuda: "Vacía usa la rama principal del repositorio.", placeholder: "main", texto: $settings.branch)
                        Fila(titulo: "Conexión", detalle: connection ?? "Comprueba que el token llega al repositorio") {
                            Button(checking ? "Probando…" : "Probar") { checkConnection() }
                                .buttonStyle(BotonChico())
                                .disabled(checking)
                        }
                    }

                    Grupo(titulo: "Grabaciones") {
                        Fila(
                            titulo: "Audio en el teléfono",
                            detalle: ByteCountFormatter.string(fromByteCount: Int64(recordingsSize), countStyle: .file)
                        ) {
                            Button("Borrar lo ya subido") {
                                model.store.deleteUploadedAudio()
                                recordingsSize = model.store.recordingsSize
                            }
                            .buttonStyle(BotonChico())
                        }
                    }

                    Text("stt-md \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "") · iPhone")
                        .font(.mono(11, relativeTo: .caption1))
                        .foregroundStyle(Color.texto3)
                        .frame(maxWidth: .infinity)
                }
                .padding(.horizontal, 20)
                .padding(.top, 8)
                .padding(.bottom, 30)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .background(Color.fondo)
        .onAppear { refresh() }
        .onChange(of: scenePhase) { _, _ in refresh() }
    }

    private var modelStatus: String {
        if let activity = model.processor.activity, activity.job == nil {
            let percent = activity.stage.fraction.map { " \(Int($0 * 100)) %" } ?? ""
            return activity.stage.label + percent
        }
        if let error = model.processor.modelError { return error }
        return Transcriber.isDownloaded(model.settings.whisperModel)
            ? "En el teléfono"
            : "Sin descargar: se baja sola con la primera reunión"
    }

    private func refresh() {
        micGranted = Recorder.hasPermission
        recordingsSize = model.store.recordingsSize
    }

    private func askForMicrophone() {
        if Recorder.permissionUndetermined {
            Task {
                _ = await Recorder.requestPermission()
                micGranted = Recorder.hasPermission
            }
        } else if let url = URL(string: UIApplication.openSettingsURLString) {
            openURL(url)
        }
    }

    private func saveGeminiKey() {
        guard !geminiKey.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        guard model.settings.setGeminiKey(geminiKey), model.settings.hasGeminiKey else {
            keychainError = "El Llavero del teléfono no quiso guardar la key."
            return
        }
        geminiKey = ""
        model.processor.kick()
    }

    private func saveGithubToken() {
        guard !githubToken.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        guard model.settings.setGithubToken(githubToken), model.settings.hasGithubToken else {
            keychainError = "El Llavero del teléfono no quiso guardar el token."
            return
        }
        keychainError = nil
        githubToken = ""
        connection = nil
        model.processor.kick()
    }

    private func checkConnection() {
        // A token still sitting in the field counts as the one to try.
        if !model.settings.hasGithubToken, !githubToken.isEmpty { saveGithubToken() }
        let config = model.settings.config
        guard let github = config.github else {
            connection = !config.hasRepository
                ? "El repositorio va como usuario/repositorio, y ahora dice «\(model.settings.repository)»."
                : "Falta el token: pégalo arriba y toca Guardar."
            return
        }
        checking = true
        connection = "Probando \(config.repository)…"
        Task {
            do {
                let branch = config.branch.isEmpty ? try await github.defaultBranch() : config.branch
                let vocabulary = try await Vocabulary.fetch(from: github, branch: branch, areasDir: config.areasDir)
                vocabulary.cache()
                connection = "Conectado a \(branch): \(vocabulary.wikilinks.count) notas, \(vocabulary.areas.count) áreas, \(vocabulary.tags.count) etiquetas"
                model.processor.kick()
            } catch {
                connection = error.localizedDescription
            }
            checking = false
        }
    }
}

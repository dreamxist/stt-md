import SwiftUI

/// The window's "Inicio": the clock, the wave and the one button.
struct HomeView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.scenePhase) private var scenePhase
    var openSettings: () -> Void

    @State private var levels = Array(repeating: 0.0, count: 31)
    @State private var micGranted = Recorder.hasPermission

    var body: some View {
        VStack(spacing: 0) {
            Cabecera(titulo: "stt-md")
            Spacer(minLength: 16)
            VStack(spacing: 22) {
                Text(model.recorder.isPaused ? "En pausa" : model.isRecording ? "Grabando" : "Lista para grabar")
                    .font(.sans(14, weight: 500, relativeTo: .subheadline))
                    .foregroundStyle(Color.texto2)
                clock
                wave
                HStack(spacing: 10) {
                    if model.isRecording {
                        pauseButton
                    }
                    action
                }
                .animation(.spring(duration: 0.25), value: model.isRecording)
                Text("micrófono · el audio no sale del teléfono")
                    .font(.mono(11, relativeTo: .caption1))
                    .foregroundStyle(Color.texto3)
            }
            Spacer(minLength: 16)
            VStack(spacing: 10) {
                status
                setup
            }
            .padding(.horizontal, 20)
            .padding(.bottom, 14)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color.fondo)
        .onChange(of: model.recorder.level) { _, level in
            levels.removeFirst()
            levels.append(level)
        }
        .onChange(of: model.isRecording) { _, recording in
            micGranted = Recorder.hasPermission
            if !recording { levels = Array(repeating: 0, count: levels.count) }
        }
        .onChange(of: scenePhase) { _, _ in micGranted = Recorder.hasPermission }
    }

    private var clock: some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            let elapsed = model.recorder.elapsed(at: context.date)
            Text(Self.clock(elapsed))
                .font(.mono(64, relativeTo: .largeTitle))
                .kerning(-2)
                .monospacedDigit()
                .foregroundStyle(model.isRecording ? Color.texto : Color.tenue)
                .contentTransition(.numericText())
        }
    }

    private var wave: some View {
        HStack(spacing: 3) {
            ForEach(levels.indices, id: \.self) { index in
                Capsule()
                    .fill(model.isRecording ? Color.punto : Color.realce)
                    .frame(width: 3, height: 3 + levels[index] * 33)
            }
        }
        .frame(height: 36)
        .animation(.linear(duration: 0.1), value: levels)
        .accessibilityHidden(true)
    }

    private var pauseButton: some View {
        Button {
            try? model.togglePause()
        } label: {
            Image(systemName: model.recorder.isPaused ? "play.fill" : "pause.fill")
                .font(.system(size: 16, weight: .medium))
                .foregroundStyle(Color.texto)
                .frame(width: 54, height: 54)
                .background(Color.lateral)
                .clipShape(Circle())
                .overlay(Circle().strokeBorder(Color.linea))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(model.recorder.isPaused ? "Continuar" : "Pausar")
        .sensoryFeedback(.impact, trigger: model.recorder.isPaused)
    }

    private var action: some View {
        Button {
            Task { try? await model.toggle() }
        } label: {
            HStack(spacing: 11) {
                RoundedRectangle(cornerRadius: model.isRecording ? 3 : 7)
                    .fill(Color.fondo)
                    .frame(width: 14, height: 14)
                Text(model.isRecording ? "Detener" : "Empezar reunión")
                    .font(.sans(16, weight: 500))
            }
            .foregroundStyle(Color.fondo)
            .padding(.leading, 22)
            .padding(.trailing, 26)
            .frame(height: 54)
            .background(Color.texto)
            .clipShape(Capsule())
        }
        .buttonStyle(.plain)
        .animation(.spring(duration: 0.25), value: model.isRecording)
        .sensoryFeedback(.impact, trigger: model.isRecording)
    }

    @ViewBuilder
    private var status: some View {
        if let notice = model.notice {
            aviso(notice, pulsing: false)
        } else if let activity = model.processor.activity {
            let percent = activity.stage.fraction.map { " \(Int($0 * 100)) %" } ?? ""
            let which = activity.job.map { " · \(Stamp.label($0.startedAt))" } ?? ""
            aviso("\(activity.stage.label)\(percent)\(which)", pulsing: true)
        } else if let waiting = model.store.pending.first(where: { $0.lastError != nil }), !model.isRecording {
            aviso(waiting.lastError ?? "", pulsing: false)
        }
    }

    private func aviso(_ text: String, pulsing: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if pulsing {
                Pulso(size: 6)
            } else {
                Circle().fill(Color.tenue).frame(width: 6, height: 6)
            }
            Text(text)
                .font(.sans(13, relativeTo: .footnote))
                .foregroundStyle(Color.texto2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
        .background(Color.lateral)
        .clipShape(RoundedRectangle(cornerRadius: 12))
    }

    /// What is still missing for a recording to end up as a note in the
    /// vault, until nothing is.
    @ViewBuilder
    private var setup: some View {
        let settings = model.settings
        let steps: [(done: Bool, text: String)] = [
            (micGranted, "Permiso de micrófono"),
            (Transcriber.isDownloaded(settings.whisperModel), "Modelo de Whisper en el teléfono"),
            (settings.hasGeminiKey, "API key de Gemini"),
            (settings.hasGithubToken && settings.repository.contains("/"), "Repositorio de GitHub"),
        ]
        if steps.contains(where: { !$0.done }), !model.isRecording {
            Button(action: openSettings) {
                VStack(alignment: .leading, spacing: 7) {
                    Text("PARA DEJARLA LISTA")
                        .font(.mono(11, relativeTo: .caption1))
                        .kerning(0.7)
                        .foregroundStyle(Color.texto3)
                    ForEach(steps, id: \.text) { step in
                        HStack(spacing: 8) {
                            Image(systemName: step.done ? "checkmark.circle.fill" : "circle")
                                .font(.system(size: 14))
                                .foregroundStyle(step.done ? Color.tenue : Color.texto2)
                            Text(step.text)
                                .font(.sans(14, relativeTo: .subheadline))
                                .foregroundStyle(step.done ? Color.texto3 : Color.texto)
                                .strikethrough(step.done, color: Color.tenue)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(14)
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.linea))
            }
            .buttonStyle(.plain)
        }
    }

    static func clock(_ seconds: TimeInterval) -> String {
        let total = max(0, Int(seconds))
        let (hours, minutes, secs) = (total / 3600, (total % 3600) / 60, total % 60)
        return hours > 0 ? String(format: "%d:%02d:%02d", hours, minutes, secs) : String(format: "%02d:%02d", minutes, secs)
    }
}

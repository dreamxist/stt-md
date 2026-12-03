import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

@main
struct SttMdWidgets: WidgetBundle {
    var body: some Widget {
        RecordControl()
        RecordingLiveActivity()
    }
}

/// The Control: what goes on the Action button, in Control Center or on the
/// Lock Screen. One press starts a meeting, the next one stops it.
struct RecordControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "stt-md.record") {
            ControlWidgetButton(action: ToggleRecordingIntent()) {
                Label("Grabar reunión", systemImage: "waveform")
            }
        }
        .displayName("Grabar reunión")
        .description("Empieza a grabar una reunión, o detiene la que se está grabando.")
    }
}

struct RecordingLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: RecordingAttributes.self) { context in
            HStack(spacing: 12) {
                BrandMark().frame(width: 30, height: 30)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title(context.state))
                        .font(.sans(15, weight: 500))
                        .foregroundStyle(Color.texto)
                        .lineLimit(1)
                    Text(subtitle(context.state))
                        .font(.mono(11))
                        .foregroundStyle(Color.texto3)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                trailing(context)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 14)
            // The Lock Screen hands the view a dark scheme over whatever
            // tint it is given: the card is Cal with Grafito ink, always.
            .environment(\.colorScheme, .light)
            .activityBackgroundTint(Color(uiColor: UIColor(hex: Palette.cal)))
            .activitySystemActionForegroundColor(Color(uiColor: UIColor(hex: Palette.grafito)))
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    BrandMark(color: .white, dot: Color(uiColor: UIColor(hex: Palette.liquen)))
                        .frame(width: 28, height: 28)
                        .padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    if context.state.phase == .recording {
                        timer(context).font(.mono(15)).foregroundStyle(.white).padding(.trailing, 4)
                    }
                }
                DynamicIslandExpandedRegion(.center) {
                    Text(title(context.state)).font(.sans(15, weight: 500)).foregroundStyle(.white).lineLimit(1)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    if context.state.phase == .recording {
                        HStack(spacing: 8) {
                            Button(intent: PauseRecordingIntent()) {
                                Label(paused(context) ? "Continuar" : "Pausar", systemImage: paused(context) ? "play.fill" : "pause.fill")
                                    .font(.sans(14, weight: 500)).frame(maxWidth: .infinity)
                            }
                            Button(intent: ToggleRecordingIntent()) {
                                Label("Detener", systemImage: "stop.fill")
                                    .font(.sans(14, weight: 500)).frame(maxWidth: .infinity)
                            }
                        }
                        .tint(.white.opacity(0.18))
                        .foregroundStyle(.white)
                    } else if let progress = context.state.progress {
                        ProgressView(value: progress).tint(.white)
                    }
                }
            } compactLeading: {
                Image(systemName: icon(context))
                    .foregroundStyle(paused(context) ? Color(uiColor: UIColor(hex: Palette.liquen)) : .white)
            } compactTrailing: {
                if context.state.phase == .recording {
                    timer(context).font(.mono(12)).foregroundStyle(.white).frame(maxWidth: 44)
                } else if let progress = context.state.progress {
                    Text("\(Int(progress * 100)) %").font(.mono(12)).foregroundStyle(.white)
                }
            } minimal: {
                Image(systemName: icon(context))
                    .foregroundStyle(.white)
            }
        }
    }

    private func title(_ state: RecordingAttributes.ContentState) -> String {
        switch state.phase {
        case .recording: state.pausedAt == nil ? "Grabando reunión" : "Reunión en pausa"
        case .processing: "Armando la nota"
        case .done: state.detail
        case .waiting: "Nota en espera"
        }
    }

    private func subtitle(_ state: RecordingAttributes.ContentState) -> String {
        switch state.phase {
        case .recording: state.pausedAt == nil ? "stt-md · audio local" : "stt-md · toca ▶ para seguir"
        case .processing: state.detail.lowercased() + (state.progress.map { " · \(Int($0 * 100)) %" } ?? "")
        case .done: "nota guardada en el vault"
        case .waiting: state.detail
        }
    }

    private func paused(_ context: ActivityViewContext<RecordingAttributes>) -> Bool {
        context.state.phase == .recording && context.state.pausedAt != nil
    }

    private func icon(_ context: ActivityViewContext<RecordingAttributes>) -> String {
        guard context.state.phase == .recording else { return "text.alignleft" }
        return paused(context) ? "pause.fill" : "waveform"
    }

    /// The audio recorded so far: it stands still while paused.
    private func timer(_ context: ActivityViewContext<RecordingAttributes>) -> some View {
        Text(
            timerInterval: (context.state.since ?? context.attributes.startedAt)...Date.distantFuture,
            pauseTime: context.state.pausedAt,
            countsDown: false
        )
            .monospacedDigit()
            .multilineTextAlignment(.trailing)
    }

    @ViewBuilder
    private func trailing(_ context: ActivityViewContext<RecordingAttributes>) -> some View {
        switch context.state.phase {
        case .recording:
            timer(context)
                .font(.mono(20))
                .foregroundStyle(Color.texto)
                .frame(maxWidth: 76)
            Button(intent: PauseRecordingIntent()) {
                Image(systemName: paused(context) ? "play.fill" : "pause.fill")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(Color.texto)
                    .frame(width: 38, height: 38)
                    .background(Color.realce)
                    .clipShape(Circle())
            }
            .buttonStyle(.plain)
            Button(intent: ToggleRecordingIntent()) {
                RoundedRectangle(cornerRadius: 3)
                    .fill(Color.fondo)
                    .frame(width: 12, height: 12)
                    .frame(width: 38, height: 38)
                    .background(Color.texto)
                    .clipShape(Circle())
            }
            .buttonStyle(.plain)
        case .processing:
            if let progress = context.state.progress {
                ProgressView(value: progress).tint(Color.texto).frame(width: 64)
            } else {
                ProgressView().tint(Color.texto)
            }
        case .done:
            Image(systemName: "checkmark").font(.system(size: 15, weight: .medium)).foregroundStyle(Color.texto2)
        case .waiting:
            Image(systemName: "clock").font(.system(size: 15, weight: .medium)).foregroundStyle(Color.texto2)
        }
    }
}

import SwiftUI

/// The window's "Notas": the vault's meetings, from the Mac and from this
/// phone, newest first, with what is still in the works on top.
struct NotesView: View {
    @Environment(AppModel.self) private var model
    @State private var query = ""

    enum Route: Hashable {
        case phone(String)
        case vault(String)
    }

    private struct Entry: Identifiable {
        var route: Route
        var date: Date
        var title: String
        var meta: String
        var summaryLine: String?
        var onlyHere: Bool
        var id: Route { route }
    }

    private var entries: [Entry] {
        let inVault = Set(model.vault.notes.map(\.path))
        // A meeting from this phone shows as the vault's copy once the sync
        // brought it back; until then, as the phone's.
        let phone = model.store.notes
            .filter { job in job.notePath.map { !inVault.contains($0) } ?? true }
            .filter { job in matches([job.title, job.summaryLine], file: Paths.note(job)) }
            .map { job in
                Entry(route: .phone(job.id), date: job.startedAt, title: job.title ?? "Reunión",
                      meta: job.meta, summaryLine: job.summaryLine, onlyHere: !job.uploaded)
            }
        let vault = model.vault.notes
            .filter { note in matches([note.title, note.summaryLine], file: Paths.note(note)) }
            .map { note in
                Entry(route: .vault(note.path), date: note.date, title: note.title,
                      meta: note.meta, summaryLine: note.summaryLine, onlyHere: false)
            }
        return (phone + vault).sorted { $0.date > $1.date }
    }

    private func matches(_ fields: [String?], file: URL) -> Bool {
        guard !query.isEmpty else { return true }
        return fields.compactMap(\.self).contains { $0.localizedCaseInsensitiveContains(query) }
            || ((try? String(contentsOf: file, encoding: .utf8))?.localizedCaseInsensitiveContains(query) ?? false)
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                Cabecera(titulo: "Notas") { sincronizar }
                buscador
                estado
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 18) {
                        if !model.store.unfinished.isEmpty {
                            enProceso
                        }
                        let entries = entries
                        if entries.isEmpty {
                            Text(vacio)
                                .font(.sans(14, relativeTo: .subheadline))
                                .foregroundStyle(Color.texto3)
                                .multilineTextAlignment(.center)
                                .frame(maxWidth: .infinity)
                                .padding(.top, 40)
                        } else {
                            VStack(spacing: 2) {
                                ForEach(entries) { entry in
                                    NavigationLink(value: entry.route) {
                                        NoteRow(title: entry.title, meta: entry.meta, summaryLine: entry.summaryLine, onlyHere: entry.onlyHere)
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                }
                .refreshable { await model.syncVault(force: true) }
            }
            .background(Color.fondo)
            .toolbar(.hidden, for: .navigationBar)
            .navigationDestination(for: Route.self) { route in
                switch route {
                case let .phone(id):
                    if let job = model.store.job(id) { NoteDetailView(job: job) }
                case let .vault(path):
                    if let note = model.vault.note(path) {
                        NoteDetailView(note: note, markdown: model.vault.markdown(note), url: model.vault.url(note))
                    }
                }
            }
            .task { await model.syncVault() }
        }
    }

    private var vacio: String {
        if !query.isEmpty { return "Ninguna nota dice eso." }
        if model.vault.syncing { return "Trayendo las reuniones del vault…" }
        return "Todavía no hay notas. Graba una reunión y aparece acá."
    }

    private var sincronizar: some View {
        Button {
            Task { await model.syncVault(force: true) }
        } label: {
            if model.vault.syncing {
                ProgressView().controlSize(.small).tint(Color.texto2)
            } else {
                Image(systemName: "arrow.triangle.2.circlepath").font(.system(size: 15, weight: .medium))
            }
        }
        .buttonStyle(.plain)
        .foregroundStyle(Color.texto2)
        .frame(width: 36, height: 36)
        .disabled(model.vault.syncing)
        .accessibilityLabel("Sincronizar con el vault")
    }

    private var estado: some View {
        Group {
            if let problem = model.vault.problem {
                Text(problem)
            } else if model.vault.syncing {
                Text("Sincronizando…")
            } else if let last = model.vault.lastSync {
                Text("\(model.vault.notes.count) reuniones en el vault · al día \(Stamp.string(last, "HH:mm"))")
            }
        }
        .font(.mono(11, relativeTo: .caption1))
        .foregroundStyle(Color.texto3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 22)
        .padding(.top, 4)
    }

    private var buscador: some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass").font(.system(size: 13)).foregroundStyle(Color.texto3)
            TextField("Buscar en las notas", text: $query)
                .font(.sans(15))
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
        }
        .padding(.horizontal, 12)
        .frame(height: 38)
        .background(Color.lateral)
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Color.linea))
        .padding(.horizontal, 20)
        .padding(.bottom, 4)
    }

    private var enProceso: some View {
        Grupo(titulo: "Sin terminar") {
            ForEach(model.store.unfinished) { job in
                let working = model.processor.activity?.job?.id == job.id
                Fila(
                    titulo: Stamp.label(job.startedAt),
                    detalle: working ? model.processor.activity?.stage.label : job.lastError ?? "En cola"
                ) {
                    if working {
                        Pulso()
                    } else {
                        Button("Reintentar") { model.processor.retry(job) }
                            .buttonStyle(BotonChico())
                    }
                }
            }
        }
        .padding(.horizontal, 6)
    }
}

private struct NoteRow: View {
    var title: String
    var meta: String
    var summaryLine: String?
    var onlyHere: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title)
                .font(.sans(16, weight: 500))
                .foregroundStyle(Color.texto)
                .lineLimit(1)
            HStack(spacing: 6) {
                Text(meta)
                if onlyHere {
                    Text("· solo en el teléfono")
                }
            }
            .font(.mono(11, relativeTo: .caption1))
            .foregroundStyle(Color.texto3)
            if let summaryLine, !summaryLine.isEmpty {
                Text(summaryLine)
                    .font(.sans(14, relativeTo: .subheadline))
                    .foregroundStyle(Color.texto2)
                    .lineLimit(2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10)
        .padding(.vertical, 10)
        .contentShape(Rectangle())
    }
}

struct NoteDetailView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    var title: String
    var meta: String
    var markdown: String
    var url: URL?
    var file: URL
    /// Only for a meeting recorded here: what is left to do with it.
    var job: Job?

    @State private var showTranscript = false

    init(job: Job) {
        title = job.title ?? "Reunión"
        meta = job.meta + (job.summaryModel.map { " · \($0)" } ?? "")
        file = Paths.note(job)
        markdown = (try? String(contentsOf: file, encoding: .utf8)) ?? ""
        url = job.noteURL.flatMap(URL.init(string:))
        self.job = job
    }

    init(note: VaultNote, markdown: String, url: URL?) {
        title = note.title
        meta = note.meta
        file = Paths.note(note)
        self.markdown = markdown
        self.url = url
        job = nil
    }

    var body: some View {
        let note = NoteBody(markdown: markdown)
        VStack(spacing: 0) {
            HStack {
                Button { dismiss() } label: {
                    Label("Notas", systemImage: "chevron.left").font(.sans(15, weight: 500))
                }
                .buttonStyle(.plain)
                .foregroundStyle(Color.texto2)
                Spacer()
            }
            .padding(.horizontal, 20)
            .frame(height: 52)

            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Text(title)
                        .font(.sans(24, weight: 500, relativeTo: .title2))
                        .kerning(-0.3)
                        .foregroundStyle(Color.texto)
                    Text(meta)
                        .font(.mono(11, relativeTo: .caption1))
                        .foregroundStyle(Color.texto3)
                        .padding(.top, 6)

                    HStack(spacing: 8) {
                        if let url {
                            Button("Abrir en GitHub") { openURL(url) }
                        } else if let job, job.status == .pending || job.status == .failed {
                            Button("Subir ahora") { model.processor.retry(job) }
                        }
                        ShareLink(item: file) { Text("Compartir") }
                    }
                    .buttonStyle(BotonChico())
                    .padding(.vertical, 16)

                    if let job, !job.uploaded, let error = job.lastError {
                        Text(error)
                            .font(.sans(13, relativeTo: .footnote))
                            .foregroundStyle(Color.texto2)
                            .padding(.bottom, 14)
                    }
                    Rectangle().fill(Color.linea).frame(height: 1).padding(.bottom, 16)

                    ForEach(note.sections) { section in
                        Text(section.title)
                            .font(.sans(15, weight: 500))
                            .foregroundStyle(Color.texto)
                            .padding(.top, 6)
                            .padding(.bottom, 6)
                        ForEach(Array(section.lines.enumerated()), id: \.offset) { _, line in
                            NoteLine(text: line)
                        }
                    }

                    if !note.transcript.isEmpty {
                        Button {
                            showTranscript.toggle()
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: showTranscript ? "chevron.down" : "chevron.right").font(.system(size: 11, weight: .medium))
                                Text("Transcripción completa").font(.sans(15, weight: 500))
                            }
                            .foregroundStyle(Color.texto)
                        }
                        .buttonStyle(.plain)
                        .padding(.top, 14)
                        if showTranscript {
                            Text(note.transcript)
                                .font(.mono(12, relativeTo: .footnote))
                                .foregroundStyle(Color.texto2)
                                .lineSpacing(3)
                                .textSelection(.enabled)
                                .padding(.top, 10)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 20)
                .padding(.bottom, 30)
            }
        }
        .background(Color.fondo)
        .toolbar(.hidden, for: .navigationBar)
    }
}

/// One line of a note's section: a bullet, a checkbox or a paragraph.
private struct NoteLine: View {
    var text: String

    var body: some View {
        let (marker, content): (String?, String) = {
            if text.hasPrefix("- [ ] ") { return ("☐", String(text.dropFirst(6))) }
            if text.hasPrefix("- [x] ") { return ("☑", String(text.dropFirst(6))) }
            if text.hasPrefix("- ") || text.hasPrefix("* ") { return ("·", String(text.dropFirst(2))) }
            return (nil, text)
        }()
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if let marker {
                Text(marker).font(.sans(15)).foregroundStyle(Color.texto3)
            }
            Text((try? AttributedString(markdown: content)) ?? AttributedString(content))
                .font(.sans(15))
                .foregroundStyle(Color.texto)
                .lineSpacing(3)
                .textSelection(.enabled)
        }
        .padding(.bottom, 6)
    }
}

/// A note's markdown, cut into what the detail screen shows: its sections
/// without the frontmatter, and the transcript apart.
struct NoteBody {
    struct Section: Identifiable {
        var title: String
        var lines: [String]
        var id: String { title }
    }

    var sections: [Section] = []
    var transcript = ""

    init(markdown: String) {
        var body = markdown
        if body.hasPrefix("---\n"), let end = body.range(of: "\n---\n", range: body.index(body.startIndex, offsetBy: 4)..<body.endIndex) {
            body = String(body[end.upperBound...])
        }
        var current: Section?
        var inTranscript = false
        for line in body.split(separator: "\n", omittingEmptySubsequences: true).map(String.init) {
            if line.hasPrefix("## ") {
                if let current, !inTranscript { sections.append(current) }
                let title = String(line.dropFirst(3))
                inTranscript = title == "Transcripción"
                current = Section(title: title, lines: [])
            } else if inTranscript {
                if line.hasPrefix("<") { continue }
                transcript += line + "\n"
            } else if line.hasPrefix("# ") {
                continue
            } else {
                current?.lines.append(line)
            }
        }
        if let current, !inTranscript { sections.append(current) }
    }
}

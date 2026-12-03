import SwiftUI

/// The grouped rows of the Mac window's settings: a small mono caption over
/// a bordered, rounded list.
struct Grupo<Content: View>: View {
    var titulo: String
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(titulo.uppercased())
                .font(.mono(11, relativeTo: .caption1))
                .kerning(0.7)
                .foregroundStyle(Color.texto3)
                .padding(.leading, 2)
            VStack(spacing: 0) {
                content
            }
            .background(Color.fondo)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.linea))
        }
    }
}

struct Fila<Trailing: View>: View {
    var titulo: String
    var detalle: String?
    @ViewBuilder var trailing: Trailing

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(titulo).font(.sans(15, weight: 500)).foregroundStyle(Color.texto)
                    if let detalle {
                        Text(detalle).font(.sans(13, relativeTo: .footnote)).foregroundStyle(Color.texto2)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                trailing
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
            .frame(minHeight: 48)
            Rectangle().fill(Color.linea).frame(height: 1)
        }
    }
}

extension Fila where Trailing == EmptyView {
    init(titulo: String, detalle: String? = nil) {
        self.init(titulo: titulo, detalle: detalle) { EmptyView() }
    }
}

/// A field inside a group: its caption above, the value in mono.
struct Campo: View {
    var titulo: String
    var ayuda: String?
    var placeholder: String = ""
    @Binding var texto: String
    var secreto = false
    var lineas = 1

    var body: some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                Text(titulo).font(.sans(15, weight: 500)).foregroundStyle(Color.texto)
                Group {
                    if secreto {
                        SecureField(placeholder, text: $texto)
                    } else if lineas > 1 {
                        TextField(placeholder, text: $texto, axis: .vertical).lineLimit(lineas...lineas * 3)
                    } else {
                        TextField(placeholder, text: $texto)
                    }
                }
                .font(.mono(13))
                .foregroundStyle(Color.texto)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                .background(Color.lateral)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.linea))
                if let ayuda {
                    Text(ayuda).font(.sans(12, relativeTo: .caption1)).foregroundStyle(Color.texto3)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 11)
            Rectangle().fill(Color.linea).frame(height: 1)
        }
    }
}

/// The window's small outlined button.
struct BotonChico: ButtonStyle {
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(.sans(13, weight: 500, relativeTo: .footnote))
            .foregroundStyle(enabled ? Color.texto : Color.tenue)
            .padding(.horizontal, 12)
            .frame(minHeight: 32)
            .background(configuration.isPressed ? Color.realce : Color.fondo)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.linea))
    }
}

/// The dot that breathes while something is going on.
struct Pulso: View {
    var color: Color = .punto
    var size: CGFloat = 7
    @State private var dim = false

    var body: some View {
        Circle()
            .fill(color)
            .frame(width: size, height: size)
            .opacity(dim ? 0.25 : 1)
            .onAppear {
                withAnimation(.easeInOut(duration: 0.7).repeatForever(autoreverses: true)) { dim = true }
            }
    }
}

/// A screen's top bar: its title on the left, in the window's weight.
struct Cabecera<Trailing: View>: View {
    var titulo: String
    @ViewBuilder var trailing: Trailing

    var body: some View {
        HStack(spacing: 9) {
            BrandMark().frame(width: 22, height: 22)
            Text(titulo).font(.sans(17, weight: 500, relativeTo: .headline)).foregroundStyle(Color.texto)
            Spacer()
            trailing
        }
        .padding(.horizontal, 20)
        .frame(height: 52)
    }
}

extension Cabecera where Trailing == EmptyView {
    init(titulo: String) {
        self.init(titulo: titulo) { EmptyView() }
    }
}

import CoreText
import SwiftUI
import UIKit

/// The ZUPAL palette of the Mac window (`src/app/ui/index.html`). Views use
/// the roles only, so dark mode is the same palette turned over.
enum Palette {
    static let cal: UInt32 = 0xFAFAF8
    static let bruma: UInt32 = 0xF1F0EC
    static let piedra: UInt32 = 0xE3E1DB
    static let liquen: UInt32 = 0x9AA39C
    static let niebla: UInt32 = 0x7C8A8F
    static let ceniza: UInt32 = 0x5E6368
    static let grafito: UInt32 = 0x1D1F22
}

extension UIColor {
    convenience init(hex: UInt32) {
        self.init(
            red: CGFloat((hex >> 16) & 0xFF) / 255,
            green: CGFloat((hex >> 8) & 0xFF) / 255,
            blue: CGFloat(hex & 0xFF) / 255,
            alpha: 1
        )
    }
}

extension Color {
    init(light: UInt32, dark: UInt32) {
        self.init(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(hex: dark) : UIColor(hex: light) })
    }

    static let fondo = Color(light: Palette.cal, dark: Palette.grafito)
    static let lateral = Color(light: Palette.bruma, dark: 0x232629)
    static let realce = Color(light: Palette.piedra, dark: 0x2A2D31)
    static let linea = Color(light: Palette.piedra, dark: 0x383C41)
    static let texto = Color(light: Palette.grafito, dark: Palette.cal)
    static let texto2 = Color(light: Palette.ceniza, dark: Palette.piedra)
    static let texto3 = Color(light: Palette.niebla, dark: Palette.liquen)
    static let tenue = Color(light: Palette.liquen, dark: Palette.ceniza)
    static let punto = Color(light: Palette.niebla, dark: Palette.niebla)
}

extension Font {
    /// Inter Tight. The bundled file is the variable font cut to 400–600.
    static func sans(_ size: CGFloat, weight: CGFloat = 400, relativeTo style: UIFont.TextStyle = .body) -> Font {
        brand("InterTight-Regular", size: size, weight: weight, style: style)
    }

    /// Geist Mono, 400–500.
    static func mono(_ size: CGFloat, weight: CGFloat = 400, relativeTo style: UIFont.TextStyle = .body) -> Font {
        brand("GeistMono-Regular", size: size, weight: weight, style: style)
    }

    private static func brand(_ name: String, size: CGFloat, weight: CGFloat, style: UIFont.TextStyle) -> Font {
        // 'wght' as a four-char code, the key CoreText wants for the axis.
        let wght = 0x7767_6874
        let descriptor = UIFontDescriptor(fontAttributes: [
            .name: name,
            UIFontDescriptor.AttributeName(rawValue: kCTFontVariationAttribute as String): [wght: weight],
        ])
        let font = UIFont(descriptor: descriptor, size: size)
        return Font(UIFontMetrics(forTextStyle: style).scaledFont(for: font))
    }
}

/// The app's mark: a waveform turning into lines of text inside a ring, with
/// the arrival dot. Same geometry as `assets/icon.svg`.
struct BrandMark: View {
    var color: Color = .texto
    var dot: Color = .punto

    var body: some View {
        Canvas { context, size in
            // The ring's box in the icon's 1024 grid, with room for the dot.
            let origin = CGPoint(x: 224, y: 224)
            let scale = min(size.width, size.height) / 576
            func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                CGPoint(x: (x - origin.x) * scale, y: (y - origin.y) * scale)
            }
            let ring = Path(ellipseIn: CGRect(
                x: (250 - origin.x) * scale, y: (250 - origin.y) * scale,
                width: 524 * scale, height: 524 * scale
            ))
            context.stroke(ring, with: .color(color), lineWidth: 26 * scale)
            var strokes = Path()
            for (from, to) in [
                (point(386, 462), point(386, 562)), (point(436, 412), point(436, 612)),
                (point(486, 476), point(486, 548)), (point(544, 452), point(640, 452)),
                (point(544, 512), point(620, 512)), (point(544, 572), point(596, 572)),
            ] {
                strokes.move(to: from)
                strokes.addLine(to: to)
            }
            context.stroke(strokes, with: .color(color), lineWidth: 28 * scale)
            let dotRect = CGRect(x: (712 - origin.x) * scale, y: (252 - origin.y) * scale, width: 60 * scale, height: 60 * scale)
            context.fill(Path(ellipseIn: dotRect), with: .color(dot))
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityHidden(true)
    }
}

import SwiftUI
import ProactiveDomain

// The standalone Command Line Tools ship SwiftUI.State without the State macro plugin.
typealias ViewState<Value> = SwiftUI.State<Value>

// The names describe use, not a particular light or dark swatch. Keep both
// sRGB values in sync with phone.css and design.html (see design.test.mjs).
extension Color {
    private static func adaptive(_ light: Int, _ dark: Int) -> Color {
        #if os(macOS)
        Color(nsColor: NSColor(name: nil) { appearance in
            let hex = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light
            return NSColor(srgbRed: CGFloat(hex >> 16) / 255,
                           green: CGFloat((hex >> 8) & 255) / 255,
                           blue: CGFloat(hex & 255) / 255, alpha: 1)
        })
        #else
        Color(uiColor: UIColor { traits in
            let hex = traits.userInterfaceStyle == .dark ? dark : light
            return UIColor(red: CGFloat(hex >> 16) / 255,
                           green: CGFloat((hex >> 8) & 255) / 255,
                           blue: CGFloat(hex & 255) / 255, alpha: 1)
        })
        #endif
    }

    static let paper = adaptive(0xFFFFFF, 0x15161F)
    static let ink = adaptive(0x191B2F, 0xF4F4FC)
    static let muted = adaptive(0x60647B, 0xB0B3CA)
    static let rule = adaptive(0xE2E4EF, 0x343747)
    static let edge = adaptive(0xC8CBDE, 0x555971)
    static let surface = adaptive(0xF3F4FA, 0x222432)
    static let rail = adaptive(0xF7F8FC, 0x191B26)
    static let raised = adaptive(0xFFFFFF, 0x20222F)
    static let brand = adaptive(0x503BC4, 0xB9AFFF)
    static let action = adaptive(0x5943D6, 0x6851DC)
    static let onAction = adaptive(0xFFFFFF, 0xFFFFFF)
    static let selection = adaptive(0xEAE7FF, 0x353052)
    static let outgoing = adaptive(0xEFEDFF, 0x302B50)
    static let outgoingInk = adaptive(0x30265E, 0xEAE7FF)
    static let success = adaptive(0x107355, 0x6ADBB3)
    static let caution = adaptive(0x93550C, 0xFFC477)
    static let danger = adaptive(0xB23449, 0xFF99AC)
    static let match = adaptive(0xFFE299, 0xFFDB80)
    static let matchInk = adaptive(0x483000, 0x382400)

    // Stable bot IDs give the same initials tile on either device, even on rename.
    static func avatarPair(_ id: String) -> (ink: Color, tile: Color) {
        Self.avatarPairs[id.utf8.reduce(0) { ($0 * 31 + Int($1)) % Self.avatarPairs.count }]
    }

    private static let avatarPairs: [(Color, Color)] = [
        (.brand, .selection),
        (adaptive(0x126658, 0x93E4D2), adaptive(0xDDF4EC, 0x1C3C38)),
        (adaptive(0x355898, 0xA9CBFF), adaptive(0xE1EDFF, 0x243651)),
        (adaptive(0x864278, 0xF1B8E1), adaptive(0xF6E4F2, 0x482B44))
    ]
}

enum Corner {
    static let control: CGFloat = 10
    static let row: CGFloat = 12
    static let card: CGFloat = 16
    static let composer: CGFloat = 20
}

extension Font {
    static var messageBody: Font {
        #if os(macOS)
        .system(size: 15.5)
        #else
        .body
        #endif
    }
}

struct Brand: View {
    var size: CGFloat = 30
    @MainActor private static let mark: Image = {
        if let url = Bundle.main.url(forResource: "apple-touch-icon", withExtension: "png") {
            #if os(macOS)
            if let image = NSImage(contentsOf: url) { return Image(nsImage: image) }
            #else
            if let image = UIImage(contentsOfFile: url.path) { return Image(uiImage: image) }
            #endif
        }
        return Image(systemName: "p.square.fill")
    }()

    var body: some View {
        Self.mark.resizable().frame(width: size, height: size)
            .clipShape(RoundedRectangle(cornerRadius: size * 0.27, style: .continuous))
            .accessibilityHidden(true)
    }
}

struct IconButton: View {
    let icon, title: String
    let action: () -> Void
    init(_ icon: String, _ title: String, action: @escaping () -> Void) {
        self.icon = icon
        self.title = title
        self.action = action
    }
    var body: some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 16, weight: .medium))
                #if os(macOS)
                .frame(width: 32, height: 32)
                #else
                .frame(width: 44, height: 44)
                #endif
                .contentShape(Rectangle())
        }.interactive(.icon).help(title).accessibilityLabel(title)
    }
}

struct Chip: View {
    @Environment(\.isEnabled) private var enabled
    let label: String
    var icon: String?
    var prominent: Bool
    var action: () -> Void
    init(_ label: String, _ icon: String? = nil, prominent: Bool = false, action: @escaping () -> Void) {
        self.label = label
        self.icon = icon
        self.prominent = prominent
        self.action = action
    }
    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                if let icon { Image(systemName: icon) }
                Text(label).fontWeight(.semibold)
            }
            .font(.body).padding(.horizontal, 14)
            #if os(macOS)
            .frame(minHeight: 35)
            #else
            .frame(minHeight: 44)
            #endif
            .foregroundStyle(enabled ? (prominent ? Color.onAction : Color.ink) : .muted)
            .background(enabled ? (prominent ? Color.action : Color.raised) : Color.surface, in: RoundedRectangle(cornerRadius: Corner.control, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: Corner.control, style: .continuous).strokeBorder(prominent ? Color.clear : Color.edge))
        }.interactive(prominent ? .primary : .pill)
    }
}

extension View {
    func followUpLabel(destructive: Bool = false) -> some View {
        let shape = RoundedRectangle(cornerRadius: Corner.control, style: .continuous)
        return font(.callout.weight(.medium)).foregroundStyle(destructive ? Color.danger : Color.brand)
            .padding(.horizontal, 12)
            #if os(iOS)
            .frame(minHeight: 44)
            #else
            .frame(minHeight: 32)
            #endif
            .background(Color.raised, in: shape)
            .overlay(shape.strokeBorder(Color.edge))
            .contentShape(Rectangle())
    }

    func tile(_ radius: CGFloat = Corner.card) -> some View {
        background(Color.raised, in: RoundedRectangle(cornerRadius: radius, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: radius, style: .continuous).strokeBorder(Color.rule))
            .shadow(color: .black.opacity(0.033), radius: 6, y: 3)
    }

    func notice(_ notice: Notice?) -> some View {
        overlay(alignment: .top) {
            NoticeView(notice: notice).padding(.horizontal).padding(.top, 10).allowsHitTesting(false)
        }
    }
}

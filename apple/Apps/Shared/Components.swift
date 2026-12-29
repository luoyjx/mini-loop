import SwiftUI
import ProactiveDomain

// The standalone Command Line Tools ship SwiftUI.State without the State macro plugin.
typealias ViewState<Value> = SwiftUI.State<Value>

extension Color {
    static let violet = Color(red: 0.34, green: 0.26, blue: 0.86)
    static let iris = Color(red: 0.62, green: 0.58, blue: 1)
    static let rule = Color.primary.opacity(0.105)
    static let surface = Color.primary.opacity(0.044)
    static let success = Color(red: 0.07, green: 0.63, blue: 0.44)
    #if os(macOS)
    static let paper = Color(nsColor: .textBackgroundColor)
    #else
    static let paper = Color(uiColor: .systemBackground)
    #endif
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
            .clipShape(RoundedRectangle(cornerRadius: size * 0.24))
            .accessibilityHidden(true)
    }
}

struct ConnectorIcon: View {
    let id: String
    var size: CGFloat = 24
    @Environment(\.colorScheme) private var scheme

    private var style: (String, Color) {
        switch id {
        case "linear": ("circle.lefthalf.striped.horizontal", .indigo)
        case "github": ("chevron.left.forwardslash.chevron.right", scheme == .dark ? .gray : Color(white: 0.12))
        case "gmail": ("envelope.fill", Color(red: 0.87, green: 0.23, blue: 0.2))
        case "calendar": ("calendar", .blue)
        case "drive": ("triangle", .green)
        default: ("puzzlepiece.extension.fill", .violet)
        }
    }

    var body: some View {
        ZStack {
            if id == "slack" {
                RoundedRectangle(cornerRadius: size * 0.24).fill(.white)
                    .overlay(RoundedRectangle(cornerRadius: size * 0.24).strokeBorder(Color.black.opacity(0.10)))
                Canvas { context, length in
                    let colors: [Color] = [.cyan, Color.success, .orange, .pink]
                    context.scaleBy(x: length.width / 24, y: length.height / 24)
                    context.translateBy(x: 12, y: 12)
                    for tint in colors {
                        context.fill(Path(roundedRect: CGRect(x: -8.8, y: -4.2, width: 8, height: 3.6), cornerRadius: 1.8), with: .color(tint))
                        context.fill(Path(ellipseIn: CGRect(x: -4.4, y: -8.8, width: 3.6, height: 3.6)), with: .color(tint))
                        context.rotate(by: .degrees(90))
                    }
                }
            } else {
                RoundedRectangle(cornerRadius: size * 0.24).fill(style.1.gradient)
                Image(systemName: style.0).font(.system(size: size * 0.54, weight: .semibold))
                    .foregroundStyle(.white)
            }
        }.frame(width: size, height: size).accessibilityHidden(true)
    }
}

struct FlowIcon: View {
    let id: String
    var size: CGFloat = 34
    var plain = false
    private var style: (String, Color) {
        switch id {
        case "release": ("shippingbox", Color.accentColor)
        case "renewals": ("doc.text", Color.success)
        case "meetings": ("calendar", .blue)
        case "reviews": ("chevron.left.forwardslash.chevron.right", .orange)
        default: ("point.3.connected.trianglepath.dotted", Color.accentColor)
        }
    }

    var body: some View {
        Image(systemName: style.0).font(.system(size: size * (plain ? 0.82 : 0.48), weight: .medium))
            .foregroundStyle(style.1).frame(width: size, height: size)
            .background(style.1.opacity(plain ? 0 : 0.105), in: RoundedRectangle(cornerRadius: size * 0.29))
            .accessibilityHidden(true)
    }
}

struct StatusLabel: View {
    let status: WorkThread.Status
    @Environment(\.colorScheme) private var scheme
    private var style: (String, Color) {
        switch status {
        case .review: ("Needs review", scheme == .dark ? .orange : Color(red: 0.67, green: 0.33, blue: 0.03))
        case .done: ("Done", .success)
        case .snoozed: ("Later", .secondary)
        case .active: ("Watching", .accentColor)
        }
    }
    var body: some View {
        HStack(spacing: 6) {
            Circle().fill(style.1).frame(width: 6, height: 6)
            Text(style.0).font(.caption.weight(.semibold))
        }.foregroundStyle(style.1).padding(.horizontal, 9).padding(.vertical, 5)
            .background(style.1.opacity(0.1), in: Capsule()).fixedSize()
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
            .foregroundStyle(prominent ? Color.white : Color.primary)
            .background(prominent ? Color.violet : Color.paper, in: RoundedRectangle(cornerRadius: 9))
            .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(Color.rule))
        }.interactive(prominent ? .primary : .pill)
    }
}

extension View {
    func tile(_ radius: CGFloat = 14) -> some View {
        background(Color.paper, in: RoundedRectangle(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).strokeBorder(Color.rule))
            .shadow(color: .black.opacity(0.033), radius: 6, y: 3)
    }

    func notice(_ notice: Notice?) -> some View {
        overlay(alignment: .top) {
            NoticeView(notice: notice).padding(.horizontal).padding(.top, 10).allowsHitTesting(false)
        }
    }
}

import SwiftUI
import ProactiveDomain

extension Color {
    static let milo = Color(red: 0.98, green: 0.35, blue: 0.095)
    static let jade = Color(red: 0.035, green: 0.65, blue: 0.45)
    static let surface = Color.primary.opacity(0.043)
    static let rule = Color.primary.opacity(0.10)
    #if os(macOS)
    static let paper = Color(nsColor: .textBackgroundColor)
    #else
    static let paper = Color(uiColor: .systemBackground)
    #endif
}

extension Date {
    var clock: String { formatted(.dateTime.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits)) }
    var stamp: String {
        let date = Calendar.current.dateComponents([.month, .day], from: self)
        return "\(date.month ?? 1) 月 \(date.day ?? 1) 日  \(clock)"
    }
}

func yuan(_ value: Int) -> String {
    "¥" + value.formatted(.number.locale(Locale(identifier: "en_US")))
}

extension FollowUp {
    var tone: Color {
        switch id {
        case "fare": Color(red: 0.17, green: 0.51, blue: 0.86)
        case "meeting": .indigo
        case "brief": .jade
        default: .milo
        }
    }
    var summary: String {
        if done || paused || waiting { return status }
        if let next { return (muted ? "静音 · " : "") + "下次检查 " + next.stamp }
        return status
    }
}

@MainActor
enum Artwork {
    static let face = load("milo")
    static let city = load("tokyo")

    private static func load(_ name: String) -> Image {
        if let url = Bundle.main.url(forResource: name, withExtension: "webp") {
            #if os(macOS)
            if let image = NSImage(contentsOf: url) { return Image(nsImage: image) }
            #else
            if let image = UIImage(contentsOfFile: url.path) { return Image(uiImage: image) }
            #endif
        }
        return Image(systemName: name == "milo" ? "sparkles" : "airplane")
    }
}

struct Face: View {
    var size: CGFloat = 36
    var body: some View {
        Artwork.face.resizable().scaledToFit().frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

struct TaskSymbol: View {
    let task: FollowUp
    var body: some View {
        Image(systemName: task.symbol)
            .font(.system(size: 16, weight: .medium))
            .foregroundStyle(task.tone)
            .frame(width: 36, height: 36)
            .background(task.tone.opacity(0.11), in: RoundedRectangle(cornerRadius: 11))
    }
}

struct IconButton: View {
    let icon: String
    let title: String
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
                .frame(width: 31, height: 31)
                #else
                .frame(width: 44, height: 44)
                #endif
                .contentShape(Rectangle())
        }.interactive(.icon).help(title).accessibilityLabel(title)
    }
}

struct Chip: View {
    let label: String
    var icon: String? = nil
    var prominent = false
    var action: () -> Void
    init(_ label: String, _ icon: String? = nil, prominent: Bool = false, action: @escaping () -> Void) {
        self.label = label
        self.icon = icon
        self.prominent = prominent
        self.action = action
    }
    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if let icon { Image(systemName: icon) }
                Text(label).fontWeight(.medium)
            }
            .font(.callout)
            .padding(.horizontal, 13)
            #if os(macOS)
            .frame(minHeight: 34)
            #else
            .frame(minHeight: 44)
            #endif
            .foregroundStyle(prominent ? Color.paper : Color.primary)
            .background(prominent ? Color.primary : Color.paper, in: Capsule())
            .overlay(Capsule().strokeBorder(Color.rule, lineWidth: 1))
            .contentShape(Capsule())
        }.interactive(prominent ? .primary : .pill)
    }
}

extension View {
    func tile(_ radius: CGFloat = 16) -> some View {
        background(Color.paper, in: RoundedRectangle(cornerRadius: radius))
            .overlay(RoundedRectangle(cornerRadius: radius).stroke(Color.rule))
            .shadow(color: .black.opacity(0.035), radius: 8, y: 3)
    }
    func tagStyle(_ color: Color = .milo) -> some View {
        font(.caption.weight(.semibold)).foregroundStyle(color)
            .padding(.horizontal, 8).padding(.vertical, 4)
            .background(color.opacity(0.09), in: Capsule())
    }
    func notice(_ notice: Notice?) -> some View {
        overlay(alignment: .top) {
            NoticeView(notice: notice)
                .padding(.horizontal).padding(.top, 9)
                .allowsHitTesting(false)
        }
    }
}

// Use the property wrapper explicitly. The standalone macOS 27 Command Line
// Tools include SwiftUI.State<Value> but do not ship the SwiftUI macro plug-in.
typealias ViewState<Value> = SwiftUI.State<Value>

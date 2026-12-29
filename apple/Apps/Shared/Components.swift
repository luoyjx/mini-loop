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

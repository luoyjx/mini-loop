import SwiftUI

/// Pointer state belongs to a single control, never to the shared workspace.
enum ControlSurface {
    case icon, sidebar, link, avatar, pill, primary, send, row, ticket

    var radius: CGFloat {
        switch self {
        case .pill, .primary, .send: 100
        case .ticket, .avatar: 18
        case .row: 16
        case .sidebar: 11
        case .link: 7
        case .icon: 9
        }
    }

    var pressScale: CGFloat {
        switch self {
        case .icon, .send: 0.89
        case .pill, .primary: 0.955
        case .sidebar, .avatar, .link: 0.978
        case .row, .ticket: 0.989
        }
    }
}

private struct HighlightKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var controlHighlighted: Bool {
        get { self[HighlightKey.self] }
        set { self[HighlightKey.self] = newValue }
    }
}

extension View {
    /// Keep the native Button's keyboard, VoiceOver and cancel-on-drag behavior.
    @ViewBuilder
    func interactive(_ surface: ControlSurface, tint: Color = .milo) -> some View {
        #if os(macOS)
        buttonStyle(DesktopButtonStyle(surface: surface, tint: tint))
        #else
        buttonStyle(.plain)
        #endif
    }

    @ViewBuilder
    func fieldOutline(_ focus: FocusState<Bool>.Binding, radius: CGFloat = 12, invalid: Bool = false) -> some View {
        #if os(macOS)
        modifier(FieldOutline(focus: focus, radius: radius, invalid: invalid))
        #else
        self
        #endif
    }
}

#if os(macOS)
private struct DesktopButtonStyle: ButtonStyle {
    let surface: ControlSurface
    let tint: Color

    func makeBody(configuration: Configuration) -> some View {
        Feedback(configuration: configuration, surface: surface, tint: tint)
    }

    private struct Feedback: View {
        let configuration: ButtonStyle.Configuration
        let surface: ControlSurface
        let tint: Color
        @Environment(\.isEnabled) private var enabled
        @Environment(\.isFocused) private var focused
        @Environment(\.accessibilityReduceMotion) private var reduced
        @Environment(\.colorSchemeContrast) private var contrast
        @ViewState private var hovering = false

        var body: some View {
            let pressed = enabled && configuration.isPressed
            let hot = enabled && (hovering || focused || pressed)
            let card = surface == .row || surface == .ticket
            let filled = surface == .send || surface == .primary
            let bordered = card || filled || surface == .pill
            let shape = RoundedRectangle(cornerRadius: surface.radius, style: .circular)
            let edge = contrast == .increased || focused ? 0.95 : 0.56
            let shade = pressed ? (card ? 0.14 : 0.23) : (card ? 0.045 : 0.11)
            let wash = surface == .sidebar && !pressed ? Color.primary.opacity(0.53) : tint
            configuration.label
                .environment(\.controlHighlighted, hot)
                .overlay {
                    shape.fill(wash.opacity(hot ? shade : 0))
                        .overlay {
                            shape.strokeBorder(tint.opacity(hot && (bordered || focused) ? edge : 0),
                                               lineWidth: focused ? 2 : 1.2)
                        }
                        .allowsHitTesting(false)
                }
                .background {
                    if card || filled {
                        shape.fill(tint.opacity(hot && !pressed ? 0.25 : 0))
                            .shadow(color: tint.opacity(0.36), radius: card ? 10 : 6, y: 3)
                    }
                }
                .scaleEffect(pressed && !reduced ? surface.pressScale : 1)
                .offset(y: card && hot && !pressed && !reduced ? -1 : 0)
                .opacity(enabled ? 1 : 0.41)
                .animation(reduced || pressed ? nil : .easeOut(duration: 0.14), value: hot)
                .animation(reduced || pressed ? nil : .snappy(duration: 0.19), value: pressed)
                // Hit-test the original bounds even when the drawing shrinks.
                .contentShape(Rectangle())
                .onHover { hovering = $0 }
                .onDisappear { hovering = false }
                .linkPointer(enabled)
        }
    }
}

private extension View {
    @ViewBuilder
    func linkPointer(_ enabled: Bool) -> some View {
        if #available(macOS 15, *) {
            pointerStyle(enabled ? .link : nil)
        } else { self }
    }
}

private struct FieldOutline: ViewModifier {
    let focus: FocusState<Bool>.Binding
    let radius: CGFloat
    let invalid: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced
    @ViewState private var hovering = false

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        let active = focus.wrappedValue
        let color: Color = invalid ? .red : .milo
        content
            .overlay {
                shape.strokeBorder(color.opacity(invalid || active ? 0.82 : (hovering ? 0.42 : 0)),
                                   lineWidth: active || invalid ? 1.6 : 1)
                    .shadow(color: color.opacity(active ? 0.18 : 0), radius: 4)
                    .allowsHitTesting(false)
                    .animation(reduced ? nil : .easeOut(duration: 0.14), value: active)
                    .animation(reduced ? nil : .easeOut(duration: 0.12), value: hovering)
            }
            .onHover { hovering = $0 }
            .contentShape(shape)
            .onTapGesture { focus.wrappedValue = true }
    }
}
#endif

/// Keep the resting arrow aligned with the other rows.
struct DisclosureMark: View {
    var tint: Color = .milo
    @Environment(\.controlHighlighted) private var hot
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        Image(systemName: "chevron.right")
            .font(.caption.weight(.semibold))
            .foregroundStyle(hot ? tint : Color.secondary.opacity(0.53))
            .offset(x: hot && !reduced ? 3 : 0)
            .accessibilityHidden(true)
    }
}

struct Notice: Identifiable {
    enum Kind {
        case success, info, warning
        var symbol: String {
            switch self {
            case .success: "checkmark.circle.fill"
            case .info: "info.circle.fill"
            case .warning: "exclamationmark.triangle.fill"
            }
        }
        var color: Color {
            switch self {
            case .success: .jade
            case .info: .blue
            case .warning: .orange
            }
        }
    }
    let id = UUID()
    let text: String
    let kind: Kind
}

struct NoticeView: View {
    let notice: Notice?
    @Environment(\.accessibilityReduceMotion) private var reduced

    var body: some View {
        ZStack {
            if let notice {
                HStack(spacing: 8) {
                    Image(systemName: notice.kind.symbol).foregroundStyle(notice.kind.color)
                    Text(notice.text).font(.callout.weight(.medium)).lineLimit(3)
                }
                .padding(.horizontal, 16).padding(.vertical, 11)
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 15))
                .overlay(RoundedRectangle(cornerRadius: 15).stroke(Color.rule))
                .shadow(color: .black.opacity(0.10), radius: 10, y: 4)
                .id(notice.id)
                .transition(reduced ? .opacity : .offset(y: -7).combined(with: .opacity))
            }
        }
        .animation(reduced ? nil : .easeOut(duration: 0.17), value: notice?.id)
    }
}

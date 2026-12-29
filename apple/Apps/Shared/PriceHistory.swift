import SwiftUI
import ProactiveDomain

struct PriceHistory: View {
    let task: FollowUp
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ViewState private var hovered: Quote.ID?
    @ViewState private var pinned: Quote.ID?
    #if os(macOS)
    @FocusState private var focused: Bool
    #endif

    // Keep the same quote selected when another check appends a new price.
    private var selection: Int? {
        guard let id = pinned ?? hovered else { return nil }
        return task.prices.firstIndex { $0.id == id }
    }

    var body: some View {
        if let latest = task.prices.last {
            let index = selection
            let quote = index.map { task.prices[$0] } ?? latest
            let delta = quote.price - task.limit
            let comparison = delta == 0 ? "等于提醒价" : (delta < 0 ? "低 " : "高 ") + yuan(abs(delta))
            #if os(macOS)
            let label = "含税往返票价走势，共 \(task.prices.count) 次"
            let status = pinned == nil ? "未固定" : "已固定"
            let value = "\(quote.at.stamp)，\(yuan(quote.price))，提醒价 \(yuan(task.limit))，\(comparison)，\(status)"
            #endif
            VStack(alignment: .leading, spacing: 12) {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(yuan(quote.price)).font(.title.weight(.semibold)).monospacedDigit()
                    Spacer(minLength: 0)
                    if pinned != nil {
                        Image(systemName: "pin.fill").font(.caption).foregroundStyle(Color.milo)
                    }
                    Text(index == nil ? "含税往返 / 人" : quote.at.stamp)
                        .font(.caption).monospacedDigit().foregroundStyle(.secondary)
                }
                chart(selected: index, color: latest.price < task.limit ? .jade : task.tone)
                    .frame(height: 78)
                    #if os(macOS)
                    .focusable()
                    .focused($focused)
                    .focusEffectDisabled()
                    #endif
                HStack(spacing: 5) {
                    Text("提醒价 \(yuan(task.limit))")
                    Spacer(minLength: 0)
                    if index != nil {
                        Text(comparison).monospacedDigit().foregroundStyle(Color.primary)
                        #if os(macOS)
                        if pinned != nil {
                            Button { togglePin(quote.id) } label: {
                                Text("取消固定").padding(.horizontal, 5).padding(.vertical, 4)
                            }
                            .interactive(.link).foregroundStyle(Color.milo)
                            .padding(.vertical, -4)
                        } else {
                            Text("· 点击固定")
                        }
                        #endif
                    } else {
                        Text("已查 \(task.prices.count) 次")
                    }
                }.font(.caption).foregroundStyle(.secondary)
            }
            .lineLimit(1).minimumScaleFactor(0.85)
            #if os(macOS)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.13), value: pinned != nil)
            .overlay {
                RoundedRectangle(cornerRadius: 10)
                    .strokeBorder(Color.milo.opacity(focused ? 0.68 : 0), lineWidth: 1.5)
                    .padding(-7).allowsHitTesting(false)
            }
            .onChange(of: focused) { _, active in
                if !active { hovered = nil }
            }
            .onKeyPress(.leftArrow) { step(-1); return .handled }
            .onKeyPress(.rightArrow) { step(1); return .handled }
            .onKeyPress(.space) { togglePin(quote.id); return .handled }
            .onKeyPress(.escape) {
                guard pinned != nil else { return .ignored }
                hovered = nil
                pinned = nil
                return .handled
            }
            .onChange(of: task.prices.first?.id) {
                hovered = nil
                pinned = nil
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(value)
            .accessibilityHint("左右方向键切换报价，空格键固定或取消固定")
            .accessibilityAction { togglePin(quote.id) }
            .accessibilityAdjustableAction { step($0 == .increment ? 1 : -1) }
            #else
            .accessibilityElement(children: .combine)
            #endif
        }
    }

    private func step(_ distance: Int) {
        let last = task.prices.count - 1
        guard last >= 0 else { return }
        pinned = task.prices[min(last, max(0, (selection ?? last) + distance))].id
    }

    private func togglePin(_ id: Quote.ID) {
        hovered = nil
        pinned = pinned == id ? nil : id
    }

    private func chart(selected: Int?, color: Color) -> some View {
        let prices = task.prices.map(\.price)
        let limit = task.limit
        let low = min(prices.min() ?? limit, limit)
        let high = max(prices.max() ?? limit, limit)
        let marker = pinned == nil ? color : Color.milo
        return GeometryReader { geometry in
            // Both drawing and hit testing use the same inset and sample spacing.
            let inset: CGFloat = 7
            let spacing = max(1, geometry.size.width - 2 * inset) / CGFloat(max(1, prices.count - 1))
            Canvas { ctx, size in
                guard let first = prices.first else { return }
                let y: (Int) -> CGFloat = { price in
                    guard high > low else { return size.height / 2 }
                    return inset + (size.height - 2 * inset) * CGFloat(high - price) / CGFloat(high - low)
                }
                var line = Path()
                var point = CGPoint(x: inset, y: y(first))
                line.move(to: point)
                for (i, price) in prices.enumerated().dropFirst() {
                    point = CGPoint(x: inset + spacing * CGFloat(i), y: y(price))
                    line.addLine(to: point)
                }
                var fill = line
                fill.addLine(to: CGPoint(x: point.x, y: size.height))
                fill.addLine(to: CGPoint(x: inset, y: size.height))
                fill.closeSubpath()
                ctx.fill(fill, with: .linearGradient(Gradient(colors: [color.opacity(0.24), color.opacity(0.01)]),
                    startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
                var threshold = Path()
                threshold.move(to: CGPoint(x: 0, y: y(limit)))
                threshold.addLine(to: CGPoint(x: size.width, y: y(limit)))
                ctx.stroke(threshold, with: .color(.secondary.opacity(0.4)), style: StrokeStyle(lineWidth: 1, dash: [4, 4]))
                ctx.stroke(line, with: .color(color), style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round))
                if let selected {
                    point = CGPoint(x: inset + spacing * CGFloat(selected), y: y(prices[selected]))
                    var guide = Path()
                    guide.move(to: CGPoint(x: point.x, y: 0))
                    guide.addLine(to: CGPoint(x: point.x, y: size.height))
                    ctx.stroke(guide, with: .color(marker.opacity(0.85)), style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    ctx.fill(Path(ellipseIn: CGRect(x: point.x - 7, y: point.y - 7, width: 14, height: 14)), with: .color(marker.opacity(0.22)))
                    ctx.fill(Path(ellipseIn: CGRect(x: point.x - 5.5, y: point.y - 5.5, width: 11, height: 11)), with: .color(.paper))
                }
                ctx.fill(Path(ellipseIn: CGRect(x: point.x - 4, y: point.y - 4, width: 8, height: 8)), with: .color(marker))
            }
            #if os(macOS)
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let location):
                    let id = nearest(location.x, inset: inset, spacing: spacing)
                    if hovered != id { hovered = id }
                case .ended: hovered = nil
                }
            }
            .onTapGesture(coordinateSpace: .local) { location in
                focused = true
                let id = nearest(location.x, inset: inset, spacing: spacing)
                togglePin(id)
            }
            #endif
        }
    }

    private func nearest(_ x: CGFloat, inset: CGFloat, spacing: CGFloat) -> Quote.ID {
        let index = Int(((x - inset) / spacing).rounded())
        return task.prices[min(task.prices.count - 1, max(0, index))].id
    }
}

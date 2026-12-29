import SwiftUI
import ProactiveDomain

struct ThreadList: View {
    @Environment(InboxStore.self) private var store
    @FocusState private var searching: Bool
    @Environment(\.accessibilityReduceMotion) private var reduced

    private static var segmentHeight: CGFloat {
        #if os(macOS)
        31
        #else
        44
        #endif
    }
    var body: some View {
        @Bindable var store = store
        let items = store.visible
        VStack(alignment: .leading, spacing: 0) {
            VStack(spacing: 16) {
                HStack {
                    #if os(macOS)
                    Text("Inbox").font(.system(size: 23, weight: .bold)).tracking(-0.55)
                    #else
                    Text(store.inbox.workspace).font(.headline)
                    Text(store.mode).foregroundStyle(.secondary).font(.caption)
                    #endif
                    Spacer()
                    if store.busy {
                        ProgressView().controlSize(.small)
                    } else if store.session != nil {
                        IconButton("arrow.clockwise", "Refresh") { Task { await store.sync(manual: true) } }
                    } else {
                        IconButton("slider.horizontal.3", "Router settings") { store.panel = .router }
                    }
                }
                HStack(spacing: 7) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Search inbox", text: $store.query)
                        .focused($searching).textFieldStyle(.plain)
                    if store.query.isEmpty {
                        #if os(macOS)
                        Text("⌘F").font(.caption).foregroundStyle(.secondary)
                        #endif
                    } else {
                        Button { store.query = ""; searching = true } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary).padding(4)
                        }.interactive(.icon).accessibilityLabel("Clear search")
                    }
                }.padding(.horizontal, 10)
                    .frame(minHeight: 36)
                    .background(Color.surface, in: RoundedRectangle(cornerRadius: 9))
                    .fieldOutline($searching, radius: 9)
                HStack(spacing: 3) {
                    ForEach(InboxFilter.allCases) { filter in
                        let active = store.filter == filter
                        Button { store.filter = filter } label: {
                            Text(filter.rawValue).font(.callout.weight(active ? .semibold : .medium))
                                .lineLimit(1).minimumScaleFactor(0.75)
                                .foregroundStyle(active ? Color.accentColor : Color.secondary)
                                .frame(maxWidth: .infinity, minHeight: Self.segmentHeight)
                                .background(Color.accentColor.opacity(active ? 0.1 : 0),
                                            in: RoundedRectangle(cornerRadius: 8))
                                .contentShape(Rectangle())
                        }.interactive(.link).accessibilityAddTraits(active ? .isSelected : [])
                    }
                }.animation(reduced ? nil : .easeOut(duration: 0.14), value: store.filter)
            }.padding(.horizontal, 18).padding(.top, 15).padding(.bottom, 15)
            Divider()
            if items.isEmpty {
                ContentUnavailableView {
                    Label(store.query.isEmpty ? "All clear" : "No matches", systemImage: "tray")
                } description: {
                    Text(store.query.isEmpty ? "No threads in this view." : "Try another term or filter.")
                } actions: {
                    if !store.query.isEmpty { Button("Clear search") { store.query = "" } }
                }
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 6) {
                            ForEach(items) { item in
                                ThreadRow(item: item).id(item.id)
                            }
                        }.padding(.horizontal, 11).padding(.vertical, 12)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .onChange(of: store.selection) { _, id in
                        if let id { proxy.scrollTo(id) }
                    }
                }
            }
        }
        .onChange(of: store.query) { _, _ in store.matchFilter() }
        .onChange(of: store.filter) { _, _ in store.matchFilter() }
        .onChange(of: store.searchFocus, initial: true) { _, value in
            if value { searching = true; store.searchFocus = false }
        }
    }
}

private struct ThreadRow: View {
    let item: WorkThread
    @Environment(InboxStore.self) private var store
    private var selected: Bool {
        #if os(macOS)
        store.current?.id == item.id
        #else
        false
        #endif
    }

    var body: some View {
        Button { store.open(item) } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 7) {
                    FlowIcon(id: item.workflowID, size: 18, plain: true)
                    Text(store.inbox.workflow(item.workflowID)?.name ?? "Workflow").font(.callout.weight(.medium))
                    Spacer(minLength: 4)
                    Text(item.stamp).font(.caption)
                }.foregroundStyle(.secondary)
                HStack(spacing: 7) {
                    if store.updates.contains(item.id) {
                        Text("NEW").font(.caption2.bold()).foregroundStyle(Color.accentColor)
                    }
                    Text(item.title).font(.headline).lineLimit(2)
                    if item.status == .review {
                        Circle().fill(Color.accentColor).frame(width: 7, height: 7)
                            .accessibilityLabel("Needs review")
                    }
                }
                Text(item.messages.last?.text ?? item.summary)
                    .foregroundStyle(.secondary).font(.body).lineLimit(2).lineSpacing(3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .multilineTextAlignment(.leading)
            .padding(14)
            .background(Color.accentColor.opacity(selected ? 0.078 : 0), in: RoundedRectangle(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.accentColor.opacity(selected ? 0.22 : 0)))
            .contentShape(Rectangle())
        }.interactive(.row).accessibilityAddTraits(selected ? .isSelected : [])
    }
}

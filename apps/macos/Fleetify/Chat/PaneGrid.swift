import FleetifyCore
import SwiftUI

/// Chats side by side (`chat/split-pane-grid.tsx`).
struct PaneGrid: View {
    /// The room between two, which can be dragged where they are beside each other.
    static let between: CGFloat = 6

    let app: AppModel
    /// How large the window is.
    let window: CGFloat

    var body: some View {
        GeometryReader { page in
            let panes = app.panes
            let shares = app.here.panes.shares
            let columns = max(1, Int(paneColumns(panes: app.here.panes, width: page.size.width)))
            let rows = (panes.count + columns - 1) / columns
            let height = max(0, (page.size.height - Self.between * CGFloat(rows - 1)) / CGFloat(max(rows, 1)))
            VStack(spacing: Self.between) {
                ForEach(0..<rows, id: \.self) { row in
                    let places = Array(row * columns..<min((row + 1) * columns, panes.count))
                    let all = places.reduce(0) { $0 + share($1, of: shares) }
                    let free = max(0, page.size.width - Self.between * CGFloat(places.count - 1))
                    HStack(spacing: 0) {
                        ForEach(places, id: \.self) { at in
                            PaneView(
                                app: app, pane: panes[at], window: window, isTop: row == 0, isFirst: at == 0,
                                size: CGSize(width: free * share(at, of: shares) / all, height: height)
                            )
                            .id(panes[at].id)
                            if at != places.last { PaneEdge(app: app, left: at) }
                        }
                    }
                }
            }
        }
    }

    private func share(_ at: Int, of shares: [Double]) -> CGFloat { shares.indices.contains(at) ? shares[at] : 1 }
}

private struct PaneView: View {
    let app: AppModel
    let pane: PaneModel
    let window: CGFloat
    /// It is at the window's top, which moves the window.
    let isTop: Bool
    /// The way back to the sidebar is over it.
    let isFirst: Bool
    let size: CGSize

    @Environment(\.look) private var look

    var body: some View {
        let isFocused = app.pane === pane
        let isOpen = pane.workspace.now.isOpen
        // Without its border.
        let inner = max(0, size.width - 2)
        let room = isOpen ? inner * 0.6 : inner
        HStack(spacing: 0) {
            ZStack(alignment: .topLeading) {
                ChatPage(app: app, chat: pane.chat, room: room)
                if isTop { DragArea().frame(height: 44) }
                ChatHead(app: app, chat: pane.chat, window: window, workspace: pane.workspace, pane: pane)
                    .padding(.leading, app.showsSidebar || !isFirst || !isTop ? 16 : 136)
            }
            // What needs more is cut at its end, not at both.
            .frame(width: room, alignment: .leading)
            .clipped()
            if isOpen {
                WorkspacePanel(app: app, chat: pane.chat, window: window, workspace: pane.workspace)
                    .frame(width: inner - room, alignment: .leading)
                    .clipped()
            }
        }
        .frame(maxHeight: .infinity)
        .padding(1)
        .background(look.theme.color.surface.card)
        .clipShape(box(8))
        .overlay {
            let border = look.theme.color.border
            box(8).strokeBorder(isFocused ? border.strong : border.subtle).allowsHitTesting(false)
        }
        .overlay { DropPlace(app: app, session: pane.id) }
        .frame(width: size.width, height: size.height)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { pane.frame = $0 }
        .onChange(of: PaneAgents(chat: pane.chat)) { before, now in
            // An agent that begins to work shows by itself.
            if before.isKnown, now.count > before.count, now.works { pane.workspace.open(.agent) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(app.name(of: pane.chat))
    }
}

/// The agents that the one of a chat has started.
private struct PaneAgents: Equatable {
    let isKnown: Bool
    let count: Int
    let works: Bool

    @MainActor
    init(chat: ChatModel) {
        isKnown = chat.status.loaded
        count = Int(chat.status.agents)
        works = chat.status.agentWorks
    }
}

/// What is between two that are beside each other.
private struct PaneEdge: View {
    let app: AppModel
    let left: Int

    @State private var isDragged = false
    @Environment(\.look) private var look

    var body: some View {
        look.ink(isDragged ? 0.35 : 0)
            .frame(width: isDragged ? 2 : 1)
            .frame(maxHeight: .infinity)
            .frame(width: PaneGrid.between)
            .contentShape(Rectangle())
            .pointer(.column)
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .named(Shell.space))
                    .onChanged { drag in
                        isDragged = true
                        app.movePaneEdge(after: left, to: drag.location.x)
                    }
                    .onEnded { _ in isDragged = false }
            )
    }
}

/// Where a session goes that is dropped now (`DropHighlight`).
struct DropPlace: View {
    let app: AppModel
    /// The session of the chat that this is over.
    let session: String

    var body: some View {
        if let target = app.rows.paneTarget, target.over == session {
            let isSplit = app.isSplit
            let blue = rgb(0x60a5fa)
            let isCenter = target.zone == .center
            let shape = box(isSplit ? 8 : 10)
            GeometryReader { place in
                let inset: CGFloat = isSplit ? 6 : 8
                let room = max(0, place.size.width - 2 * inset)
                let width = isCenter ? room : room * (isSplit ? 0.4 : 0.5)
                shape
                    .fill(blue.opacity(isCenter ? 0.1 : 0.12))
                    .overlay {
                        shape.strokeBorder(
                            blue.opacity(isCenter ? 0.55 : 0.65), style: StrokeStyle(lineWidth: 2, dash: [6, 4])
                        )
                    }
                    .overlay {
                        Line(dropSays(zone: target.zone, isSplit: isSplit), isSplit ? 10.5 : 11.5, .semibold)
                            .foregroundStyle(blue.opacity(0.95))
                    }
                    .frame(width: width)
                    .padding(.vertical, inset)
                    .offset(x: target.zone == .right ? inset + room - width : inset)
            }
            .allowsHitTesting(false)
        }
    }
}

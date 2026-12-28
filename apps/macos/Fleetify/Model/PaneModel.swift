import AppKit
import FleetifyCore
import Observation
import SwiftUI

/// One of several chats that are side by side (`chat/split-pane-grid.tsx`), with
/// what is open beside it.
@MainActor
@Observable
final class PaneModel: Identifiable {
    let chat: ChatModel
    let workspace: WorkspaceModel
    /// Where it is in the window.
    @ObservationIgnored var frame = CGRect.zero
    /// Follows the chat's composer, also while the window is closed.
    @ObservationIgnored private var composing: Task<Void, Never>?

    nonisolated let id: String

    init(chat: ChatModel, core: Core) {
        self.chat = chat
        id = chat.session
        workspace = WorkspaceModel(core: core)
        composing = Task { [composer = chat.composer] in await composer.follow() }
    }

    /// Ends what goes on for it.
    func close() {
        composing?.cancel()
        workspace.closeAll()
    }
}

/// Where a session goes that is dragged over a chat.
struct PaneTarget: Equatable {
    /// The session of that chat.
    let over: String
    let zone: DropZone
}

extension AppModel {
    /// The one that the keys and the sidebar are for.
    var pane: PaneModel? { here.session.flatMap { session in panes.first { $0.id == session } } }

    var isSplit: Bool { pane != nil }

    /// The sessions whose chats show.
    var shownSessions: [String] {
        if isSplit { return panes.map(\.id) }
        return chat.flatMap { $0.draft == nil ? [$0.session] : nil } ?? []
    }

    /// What is under a session that is dragged to `point`.
    func paneTarget(at point: CGPoint) -> PaneTarget? {
        guard start == .up, let chat, !isCovered else { return nil }
        let frame: CGRect
        let session: String
        if isSplit {
            guard let pane = panes.first(where: { $0.frame.contains(point) }) else { return nil }
            (frame, session) = (pane.frame, pane.id)
        } else {
            guard chatFrame.contains(point) else { return nil }
            (frame, session) = (chatFrame, chat.session)
        }
        let zone = dropZone(fromLeft: point.x - frame.minX, width: frame.width, isSplit: isSplit)
        return PaneTarget(over: session, zone: zone)
    }

    func drop(_ session: String, on target: PaneTarget) {
        // Fleet's own has its place on Fleet's page. A session that isn't started
        // yet has nothing to stand beside.
        if fleetMap?.panel?.isFleets(session) == true || chat?.draft != nil { return openChat(session) }
        move { $0.dropIn(over: target.over, zone: target.zone, sessionId: session) }
        composer?.focus()
    }

    func closePane(_ session: String) {
        move { $0.closePane(sessionId: session) }
        composer?.focus()
    }

    /// The pointer is pressed in the chat that is there.
    func turnToPane(at point: CGPoint) {
        guard isSplit, let pressed = panes.first(where: { $0.frame.contains(point) }), pressed !== pane else { return }
        move { $0.focusPane(sessionId: pressed.id) }
        // What is pressed takes the keyboard from it, if it wants that.
        composer?.focus()
    }

    /// The keyboard may have come into another chat without the pointer.
    func turnToPane(with view: NSView?) {
        guard isSplit, let view, let whole = view.window?.contentView?.bounds.height else { return }
        let place = view.convert(view.visibleRect, to: nil)
        let middle = CGPoint(x: place.midX, y: whole - place.midY)
        guard let entered = panes.first(where: { $0.frame.contains(middle) }), entered !== pane else { return }
        move { $0.focusPane(sessionId: entered.id) }
    }

    /// Moves the edge between the chat at `left` and the next one to `x`.
    func movePaneEdge(after left: Int, to x: CGFloat) {
        guard panes.indices.contains(left + 1) else { return }
        let (start, end) = (panes[left].frame.minX, panes[left + 1].frame.maxX)
        let whole = max(end - start - PaneGrid.between, 1)
        move { $0.partPanes(left: UInt32(left), share: (x - start - PaneGrid.between / 2) / whole) }
    }
}

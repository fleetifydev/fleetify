import FleetifyCore
import Observation
import SwiftUI

/// The rows of the sidebar as the pointer meets them: where they are, the card
/// beside one, and the one that is dragged. Places are in the window, from its
/// top left.
@MainActor
@Observable
final class RowsModel {
    /// The session whose card is open.
    private(set) var card: String?
    /// The row beside which it is.
    private(set) var cardBeside = CGRect.zero
    /// The session whose row is dragged.
    private(set) var dragged: DraggedRow?
    /// Where the pointer has it.
    private(set) var dragPoint = CGPoint.zero
    /// The row that would take it.
    private(set) var dropTarget: String?
    /// It is over the place that pins and unpins.
    private(set) var isOverPinZone = false
    /// The chat that would take it.
    private(set) var paneTarget: PaneTarget?

    @ObservationIgnored private var frames = Places()
    @ObservationIgnored private var headings = Places()
    /// The part of the window that shows the list.
    @ObservationIgnored var viewport = CGRect.zero
    @ObservationIgnored var pinZone = CGRect.null
    /// The row that the pointer is on.
    @ObservationIgnored private var hovered: String?
    @ObservationIgnored private var cardOpens: Task<Void, Never>?
    @ObservationIgnored private var cardCloses: Task<Void, Never>?
    /// The button came up at the end of a drag, which doesn't press the row.
    @ObservationIgnored private var hasJustDropped = false

    struct DraggedRow: Equatable {
        let id: String
        let title: String
        let pinned: Bool
        /// Where the pointer took it, from its top left.
        let grip: CGSize
        let width: CGFloat
    }

    // MARK: Where the rows are

    /// Places by the name of what is there, each with the view that said so.
    private struct Places {
        private var known: [String: (frame: CGRect, view: UUID)] = [:]

        subscript(name: String) -> CGRect? { known[name]?.frame }

        /// A view takes back only what it said itself: what moves under another
        /// heading is a new view there, which may come before the old one goes.
        mutating func set(_ name: String, _ frame: CGRect, by view: UUID) {
            if !frame.isNull {
                known[name] = (frame, view)
            } else if known[name]?.view == view {
                known[name] = nil
            }
        }

        func name(at point: CGPoint) -> String? {
            known.first { $0.value.frame.contains(point) }?.key
        }
    }

    /// `frame` is null for one that is folded away or gone. `view` is the ID of
    /// the view that says it.
    func place(_ id: String, _ frame: CGRect, by view: UUID) {
        frames.set(id, frame, by: view)
    }

    func placeHeading(_ name: String, _ frame: CGRect, by view: UUID) {
        headings.set(name, frame, by: view)
    }

    func session(at point: CGPoint) -> String? {
        viewport.contains(point) ? frames.name(at: point) : nil
    }

    func isHeading(at point: CGPoint) -> Bool {
        viewport.contains(point) && headings.name(at: point) != nil
    }

    // MARK: The card

    /// The pointer came to rest on a row, or left it. The card opens a moment
    /// after, unless `isBusy` says that something else is open by then.
    func hover(_ id: String, _ isOver: Bool, isBusy: @escaping @MainActor () -> Bool) {
        guard isOver else {
            // The next row may have said that the pointer is on it already.
            guard hovered == id else { return }
            hovered = nil
            cardOpens?.cancel()
            closeCardSoon()
            return
        }
        hovered = id
        cardOpens?.cancel()
        if card == id {
            cardCloses?.cancel()
            return
        }
        cardOpens = Task {
            try? await Task.sleep(for: .milliseconds(400))
            guard !Task.isCancelled, dragged == nil, !isBusy(), let beside = frames[id] else { return }
            cardCloses?.cancel()
            cardBeside = beside
            card = id
        }
    }

    func keepCard() {
        cardCloses?.cancel()
    }

    func closeCardSoon() {
        cardCloses?.cancel()
        cardCloses = Task {
            try? await Task.sleep(for: .milliseconds(200))
            if !Task.isCancelled { closeCard() }
        }
    }

    func closeCard() {
        cardOpens?.cancel()
        cardCloses?.cancel()
        if card != nil { card = nil }
    }

    // MARK: Dragging

    /// The pointer moved with a row. `canDrop` says whether a row takes it, and
    /// `pane` which chat.
    func drag(
        _ row: SessionRow, from start: CGPoint, to point: CGPoint, pane: PaneTarget?, canDrop: (String) -> Bool
    ) {
        if dragged?.id != row.id {
            guard let frame = frames[row.id] else { return }
            closeCard()
            dragged = DraggedRow(
                id: row.id,
                title: row.title,
                pinned: row.pinned,
                grip: CGSize(width: start.x - frame.minX, height: start.y - frame.minY),
                width: frame.width
            )
        }
        dragPoint = point
        let isOver = viewport.contains(point) && pinZone.contains(point)
        if isOver != isOverPinZone { isOverPinZone = isOver }
        let under = isOver ? nil : session(at: point)
        let target = under.flatMap { $0 != row.id && canDrop($0) ? $0 : nil }
        if target != dropTarget { dropTarget = target }
        if pane != paneTarget { paneTarget = pane }
    }

    /// Where a dragged row was let go.
    enum Drop {
        case on(String)
        case onPinZone
        case onPane(PaneTarget)
    }

    /// Lets go of the dragged row. Nothing where nothing takes it.
    func drop() -> (row: DraggedRow, at: Drop)? {
        guard let row = dragged else { return nil }
        let place: Drop? = isOverPinZone ? .onPinZone : dropTarget.map(Drop.on) ?? paneTarget.map(Drop.onPane)
        endDrag()
        return place.map { (row, $0) }
    }

    /// The drag is over, whatever became of it.
    func endDrag() {
        guard dragged != nil else { return }
        dragged = nil
        dropTarget = nil
        paneTarget = nil
        isOverPinZone = false
        pinZone = .null
        hasJustDropped = true
        Task { hasJustDropped = false }
    }

    /// Whether letting go of the button presses the row it is over.
    var takesPress: Bool { dragged == nil && !hasJustDropped }
}

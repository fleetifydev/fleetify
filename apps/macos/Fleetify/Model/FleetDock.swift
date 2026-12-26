import AppKit
import FleetifyCore
import Observation

/// What stands at the top of Fleet's map: the island, or the control centre that
/// it opens to (`fleet/fleet-island.tsx`).
///
/// It opens while the pointer rests on it, and stays open once the user presses
/// it or is at work in it.
@MainActor
@Observable
final class FleetDock {
    /// How long the pointer rests on it before it opens, so that passing over it
    /// does nothing, and how long it stays open without it. In seconds.
    private static let opens = 0.14
    private static let closes = 0.26

    /// The control centre, while it is open.
    private(set) var control: FleetControlModel?

    @ObservationIgnored private let core: Core
    @ObservationIgnored weak var map: FleetMapModel?
    /// It stays open without the pointer.
    @ObservationIgnored private var isHeld = false
    /// It stays closed until the pointer has left it.
    @ObservationIgnored private var isQuiet = false
    /// The pointer is on it.
    @ObservationIgnored private var isOver = false
    /// The pointer is where it opens.
    @ObservationIgnored private var isArmed = false
    /// The island's buttons that the pointer is on. They have to be reached while
    /// it is closed.
    @ObservationIgnored private var buttons: Set<UUID> = []
    /// Opens it, or closes it.
    @ObservationIgnored private var waiting: Task<Void, Never>?

    init(core: Core) {
        self.core = core
    }

    private func wait(_ next: @escaping @MainActor () async -> Void) {
        waiting?.cancel()
        waiting = Task { await next() }
    }

    private func stopWaiting() {
        waiting?.cancel()
        waiting = nil
    }

    // MARK: Open and closed

    private func open() {
        guard control == nil, let map else { return }
        let control = FleetControlModel(core: core, map: map)
        control.hold = { [weak self] in self?.hold() }
        control.close = { [weak self] in self?.close() }
        self.control = control
    }

    private func hold() {
        isHeld = true
        stopWaiting()
    }

    /// The island was pressed.
    func press() {
        open()
        hold()
    }

    /// Opens it for something to be typed in its search field.
    func search() {
        press()
        control?.search()
    }

    func close() {
        isHeld = false
        stopWaiting()
        guard let control else { return }
        self.control = nil
        control.end()
    }

    /// Closes it, with what is typed in it kept.
    func leave() {
        control?.settle()
        close()
    }

    /// One of the island's buttons was pressed, not the island.
    func keepQuiet() {
        isQuiet = true
        stopWaiting()
    }

    // MARK: The pointer

    /// The pointer moved on it.
    func moved() {
        if !isOver {
            isOver = true
            return entered()
        }
        guard control == nil else { return }
        if !buttons.isEmpty { disarm() } else if !isArmed { entered() }
    }

    func moved(onto button: UUID) {
        buttons.insert(button)
        if control == nil { disarm() }
    }

    /// The pointer left the button, or that went away under it.
    func moved(off button: UUID) {
        buttons.remove(button)
    }

    private func disarm() {
        stopWaiting()
        isArmed = false
    }

    private func entered() {
        // While the map is dragged over it, the pointer is the map's.
        guard !isQuiet, NSEvent.pressedMouseButtons == 0 else {
            isArmed = false
            return
        }
        isArmed = true
        wait { [weak self] in
            guard await rest(Self.opens) else { return }
            self?.open()
        }
    }

    func left() {
        (isOver, isQuiet, isArmed, buttons) = (false, false, false, [])
        guard !isHeld, control != nil else { return stopWaiting() }
        wait { [weak self] in
            repeat {
                guard await rest(Self.closes) else { return }
                // The list of one of its fields may be open over it.
            } while self?.closesNow() == false
        }
    }

    /// Leaves it unless something is open over it.
    private func closesNow() -> Bool {
        guard map?.isCovered() != true else { return false }
        leave()
        return true
    }

    /// A press somewhere in the window, before it reaches what is there.
    func pressed(at point: CGPoint) {
        guard let control, map?.isCovered() != true else { return }
        if map?.covers[.island]?.contains(point) == true {
            control.pressed(at: point)
        } else {
            _ = closesNow()
        }
    }
}

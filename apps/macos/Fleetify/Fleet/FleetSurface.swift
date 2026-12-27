import AppKit
import FleetifyCore
import SwiftUI

/// Lies over the map and hears what the pointer does there. It also gives the
/// map its frames, at the pace of the display that it is on.
struct FleetSurface: NSViewRepresentable {
    let map: FleetMapModel

    func makeNSView(context _: Context) -> FleetSurfaceView { FleetSurfaceView(map: map) }

    func updateNSView(_: FleetSurfaceView, context _: Context) {}
}

final class FleetSurfaceView: NSView, NSViewToolTipOwner {
    /// Of a wheel's line, WebKit makes this many px.
    private static let line: CGFloat = 40

    private let map: FleetMapModel
    private var link: CADisplayLink?
    private var hand = FleetHand.open
    /// The button that is down since a press on the map.
    private var held: Held?
    /// Lays out the hints anew, once the map rests.
    private var laying: Task<Void, Never>?
    private var hints: [CGRect] = []
    /// What the fingers began to scroll is in a card, not the map.
    private var scrollsCard = false

    private enum Held {
        case left, middle
    }

    init(map: FleetMapModel) {
        self.map = map
        super.init(frame: .zero)
        map.surface = self
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override var isFlipped: Bool { true }

    override var acceptsFirstResponder: Bool { true }

    // MARK: Its window

    override func viewWillMove(toWindow new: NSWindow?) {
        super.viewWillMove(toWindow: new)
        guard window != nil else { return }
        NotificationCenter.default.removeObserver(self)
        // It holds this view until then.
        link?.invalidate()
        link = nil
        laying?.cancel()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard let window else { return }
        let link = displayLink(target: self, selector: #selector(tick(_:)))
        link.add(to: .main, forMode: .common)
        self.link = link
        map.pace = { [weak self] in self?.run($0) }
        run(map.frames)

        let center = NotificationCenter.default
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            center.addObserver(self, selector: #selector(focusChanged(_:)), name: name, object: window)
        }
        center.addObserver(
            self,
            selector: #selector(sightChanged(_:)),
            name: NSWindow.didChangeOcclusionStateNotification,
            object: window
        )
        map.setFocused(window.isKeyWindow)
        // Its keys work at once, unless the user is typing somewhere.
        if !(window.firstResponder is NSTextView) { window.makeFirstResponder(self) }
    }

    @objc private func focusChanged(_: Notification) {
        map.setFocused(window?.isKeyWindow == true)
    }

    @objc private func sightChanged(_: Notification) {
        guard let window else { return }
        map.setVisible(window.occlusionState.contains(.visible))
    }

    // MARK: Frames

    private func run(_ frames: FleetMapModel.Frames) {
        link?.isPaused = frames == .none
        // The lines breathe so slowly that these are enough.
        link?.preferredFrameRateRange =
            frames == .few ? CAFrameRateRange(minimum: 24, maximum: 30, preferred: 30) : .default
        laying?.cancel()
        guard frames != .all else { return }
        laying = Task { [weak self] in
            // The cards are laid out after the frame that this comes from.
            guard await rest(0.1) else { return }
            self?.layHints()
        }
    }

    @objc private func tick(_: CADisplayLink) {
        map.frame()
        guard map.hand != hand else { return }
        hand = map.hand
        if held != nil || isUnderPointer && isOnTop(window?.mouseLocationOutsideOfEventStream) { cursor.set() }
    }

    // MARK: Hints

    private func layHints() {
        let seen = map.tips.places(on: map).map { $0.place.intersection(bounds) }.filter { !$0.isEmpty }
        // One that shows would go, and cards say something new every second.
        guard seen != hints else { return }
        hints = seen
        removeAllToolTips()
        for place in seen { addToolTip(place, owner: self, userData: nil) }
    }

    func view(
        _: NSView,
        stringForToolTip _: ToolTipTag,
        point: NSPoint,
        userData _: UnsafeMutableRawPointer?
    ) -> String {
        // The places stay while something else lies over them.
        guard !map.isUnderneath, isOnTop(window?.mouseLocationOutsideOfEventStream) else { return "" }
        return map.tips.places(on: map).last { $0.place.contains(point) }?.says ?? ""
    }

    // MARK: The pointer

    private func place(of event: NSEvent) -> CGPoint { convert(event.locationInWindow, from: nil) }

    /// The view at a point of the window.
    private func view(at point: NSPoint?) -> NSView? {
        guard let point, let content = window?.contentView else { return nil }
        return content.hitTest(content.superview?.convert(point, from: nil) ?? point)
    }

    /// Nothing that hears the pointer itself lies over the map at a point of the
    /// window.
    private func isOnTop(_ point: NSPoint?) -> Bool {
        let view = view(at: point)
        return view === self || view is FleetGroundView
    }

    /// The pointer is over an open card's body, with nothing in front of that.
    private func isOnBody(_ event: NSEvent) -> Bool {
        let point = place(of: event)
        return bounds.contains(point) && !map.isUnderneath && !map.isCovered() && map.isOnBody(point)
    }

    private var cursor: NSCursor {
        switch hand {
        case .open: .openHand
        case .closed: .closedHand
        case .points: .pointingHand
        }
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        tracksOnce([.mouseMoved, .mouseEnteredAndExited, .cursorUpdate, .activeInKeyWindow])
    }

    override func mouseMoved(with event: NSEvent) {
        let isOnTop = isOnTop(event.locationInWindow)
        guard isOnTop || isOnBody(event) else { return map.left() }
        map.moved(to: place(of: event), isHeld: false)
        // What can be pressed in a card has a pointer of its own.
        if isOnTop { cursor.set() }
    }

    override func cursorUpdate(with event: NSEvent) {
        if isOnTop(event.locationInWindow) { cursor.set() }
    }

    override func mouseExited(with _: NSEvent) {
        if held == nil { map.left() }
    }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        // With Control held it is a right one.
        if !event.modifierFlags.contains(.control) { press(event, .left) }
    }

    override func mouseDragged(with event: NSEvent) { drag(event) }

    override func mouseUp(with event: NSEvent) { release(event, .left) }

    override func otherMouseDown(with event: NSEvent) {
        if event.buttonNumber == 2 { press(event, .middle) }
    }

    override func otherMouseDragged(with event: NSEvent) { drag(event) }

    override func otherMouseUp(with event: NSEvent) {
        if event.buttonNumber == 2 { release(event, .middle) }
    }

    private func press(_ event: NSEvent, _ button: Held) {
        guard held == nil else { return }
        held = button
        map.pressed(at: place(of: event), isMiddle: button == .middle)
    }

    private func drag(_ event: NSEvent) {
        if held != nil { map.moved(to: place(of: event), isHeld: true) }
    }

    private func release(_ event: NSEvent, _ button: Held) {
        guard held == button else { return }
        held = nil
        let picks = !event.modifierFlags.isDisjoint(with: [.shift, .command])
        map.released(at: place(of: event), isMiddle: button == .middle, count: event.clickCount, picks: picks)
        // A pointer that left with the button down isn't heard of again.
        if !isOnTop(event.locationInWindow) { map.left() }
    }

    /// Hears the wheel and the trackpad over an open card, before what is in the
    /// card does. True where the map took it.
    func hears(_ event: NSEvent) -> Bool {
        let view = view(at: event.locationInWindow)
        let isOver = view !== self && isOnBody(event)
        if event.type == .magnify {
            if isOver { magnify(with: event) }
            return isOver
        }
        // One movement of the fingers goes on where it began.
        if event.phase.contains(.began) || event.phase.isEmpty && event.momentumPhase.isEmpty {
            let scroll = isOver ? view?.enclosingScrollView : nil
            let height = scroll?.documentView?.frame.height ?? 0
            scrollsCard = height > (scroll?.contentView.bounds.height ?? 0) + 1
        }
        guard isOver else { return false }
        if scrollsCard, event.modifierFlags.isDisjoint(with: [.command, .control]) {
            map.cardScrolled()
            return false
        }
        scrollWheel(with: event)
        return true
    }

    override func scrollWheel(with event: NSEvent) {
        let isNotch = !event.hasPreciseScrollingDeltas
        let unit = isNotch ? Self.line : 1
        var delta = CGSize(width: event.scrollingDeltaX * unit, height: event.scrollingDeltaY * unit)
        let keys = event.modifierFlags
        if !keys.isDisjoint(with: [.command, .control]) {
            return map.zoomed(at: place(of: event), by: exp(0.008 * delta.height))
        }
        if keys.contains(.shift), delta.width == 0 { delta = CGSize(width: delta.height, height: 0) }
        if delta != .zero { map.scrolled(by: delta, isNotch: isNotch) }
    }

    override func magnify(with event: NSEvent) {
        map.zoomed(at: place(of: event), by: max(0.1, 1 + event.magnification))
    }

    // MARK: The keyboard

    /// The window hears of the keys first. Those that mean nothing on the map
    /// are no mistake to beep at. A Tab that comes here goes to the next button.
    override func keyDown(with event: NSEvent) {
        let isTab = event.keyCode == 48
        if isTab || event.modifierFlags.contains(.command) { super.keyDown(with: event) }
    }
}

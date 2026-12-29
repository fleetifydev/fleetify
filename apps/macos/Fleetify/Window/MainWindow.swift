import AppKit
import SwiftUI

/// Sets up the window that it is in: clear, so that the sidebar shows what is
/// behind it, with its buttons in the sidebar's top row, and with the keys and
/// presses that are the window's.
struct MainWindow: NSViewRepresentable {
    static let id = "main"

    /// How high the row is that has the window's buttons.
    static let topRow: CGFloat = 44

    /// `MAIN_SIZE` in ui/src/App.tsx.
    static let size = CGSize(width: 1500, height: 960)

    /// `ONBOARDING_SIZE` there: the screens before the app.
    static let small = CGSize(width: 760, height: 740)

    /// The app in it, once somebody is signed in, or the first set-up before it.
    let model: AppModel?
    let setUp: SetUpModel?
    let isLarge: Bool

    func makeNSView(context _: Context) -> MainWindowView { MainWindowView(isLarge: isLarge) }

    func updateNSView(_ view: MainWindowView, context _: Context) {
        view.show(model, setUp: setUp, isLarge: isLarge)
    }
}

final class MainWindowView: NSView {
    private var model: AppModel?
    private var setUp: SetUpModel?
    private var isLarge: Bool
    private let buttons = WindowButtons()
    private var events: Any?
    /// Where the window was when it closed, for when the Dock opens it again.
    private static var lastFrame: NSRect?

    init(isLarge: Bool) {
        self.isLarge = isLarge
        super.init(frame: .zero)
    }

    /// The app comes and goes with who is signed in, and the window takes the size
    /// of what is in it.
    fileprivate func show(_ model: AppModel?, setUp: SetUpModel?, isLarge: Bool) {
        (self.model, self.setUp) = (model, setUp)
        guard isLarge != self.isLarge else { return }
        self.isLarge = isLarge
        Self.lastFrame = nil
        // Not while SwiftUI still updates.
        Task {
            guard let window, isLarge == self.isLarge, !window.styleMask.contains(.fullScreen) else { return }
            window.setFrame(Self.middle(of: window, isLarge: isLarge), display: true)
            buttons.keep(in: window)
        }
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override func viewWillMove(toWindow new: NSWindow?) {
        super.viewWillMove(toWindow: new)
        guard let window, new !== window else { return }
        if isLarge { Self.lastFrame = window.frame }
        if let events { NSEvent.removeMonitor(events) }
        events = nil
        // Nothing stays open in a window that opens again.
        model?.closeMenu()
        model?.composer?.close()
        model?.composer?.stopListening()
        model?.keepName()
        model?.rows.endDrag()
        model?.rows.closeCard()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard let window else { return }
        window.isOpaque = false
        window.backgroundColor = .clear
        window.animationBehavior = .documentWindow
        // The sidebar's top row and a page's header move it.
        window.isMovableByWindowBackground = false
        // It opens where the code below says, not where it was last time.
        window.isRestorable = false
        window.setFrameAutosaveName("")
        window.setFrame(Self.lastFrame ?? Self.middle(of: window, isLarge: isLarge), display: true)
        buttons.keep(in: window)
        listen(in: window)
    }

    /// The exact middle of the main display, at the size that is needed.
    private static func middle(of window: NSWindow, isLarge: Bool) -> NSRect {
        guard let screen = window.screen ?? NSScreen.screens.first else { return window.frame }
        let wanted = isLarge ? MainWindow.size : MainWindow.small
        let (whole, free) = (screen.frame, screen.visibleFrame)
        let size = NSSize(
            width: min(wanted.width, free.width),
            height: min(wanted.height, free.height)
        )
        return NSRect(
            x: whole.midX - size.width / 2,
            y: min(max(whole.midY - size.height / 2, free.minY), free.maxY - size.height),
            width: size.width,
            height: size.height
        )
    }

    /// Has the model see the keys and presses in the window first.
    private func listen(in window: NSWindow) {
        guard events == nil else { return }
        let seen: NSEvent.EventTypeMask = [
            .keyDown, .leftMouseDown, .rightMouseDown, .leftMouseUp, .scrollWheel, .magnify,
        ]
        events = NSEvent.addLocalMonitorForEvents(matching: seen) { [weak self, weak window] event in
            guard let self, let window, event.window === window else { return event }
            return takes(event, in: window) ? nil : event
        }
    }

    /// Hands the wheel's way up or down on to the page around what scrolls only to
    /// the side. SwiftUI's keeps it for itself, and the page would stop there.
    private func passesOn(_ event: NSEvent, in window: NSWindow) -> Bool {
        guard abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX), let content = window.contentView else {
            return false
        }
        let place = content.superview?.convert(event.locationInWindow, from: nil) ?? event.locationInWindow
        let hit = content.hitTest(place)
        guard let inner = hit as? NSScrollView ?? hit?.enclosingScrollView, let held = inner.documentView,
            held.frame.width > inner.contentView.bounds.width + 1,
            held.frame.height <= inner.contentView.bounds.height + 1, let page = inner.enclosingScrollView
        else { return false }
        page.scrollWheel(with: event)
        return true
    }

    /// Where the pointer was, from the window's top left corner.
    private func place(of event: NSEvent, in window: NSWindow) -> CGPoint {
        let height = window.contentView?.bounds.height ?? window.frame.height
        return CGPoint(x: event.locationInWindow.x, y: height - event.locationInWindow.y)
    }

    private func takes(_ event: NSEvent, in window: NSWindow) -> Bool {
        if let setUp {
            switch event.type {
            case .keyDown: return setUp.takes(key: event)
            // It writes the rest of its message at once.
            case .rightMouseDown: setUp.core.finishWriting()
            case .leftMouseDown: setUp.app.pressed(at: place(of: event, in: window))
            case .scrollWheel: return setUp.app.scrolled(event, at: place(of: event, in: window))
            default: break
            }
            return false
        }
        guard let model else { return false }
        if event.type == .keyDown { return model.takes(key: event) }
        if event.type == .magnify { return model.pinched(event) }
        if event.type == .leftMouseUp {
            // The gesture hears of it after this. One that the system broke off
            // never does.
            Task { model.rows.endDrag() }
            return false
        }
        let point = place(of: event, in: window)
        if event.type == .scrollWheel { return model.scrolled(event, at: point) || passesOn(event, in: window) }
        model.pressed(at: point, count: event.clickCount)
        // macOS leaves it to the app that a press with Control held is a right one.
        let isRight = event.type == .rightMouseDown || event.modifierFlags.contains(.control)
        return isRight && model.openMenu(at: point)
    }
}

/// Holds the window's buttons 22 points in from its top left corner, in the
/// middle of the sidebar's top row (`src-tauri/src/shell/traffic_lights.rs`).
/// AppKit puts them back whenever it lays the title bar out.
@MainActor
final class WindowButtons {
    /// Where the middle of the first button is.
    private static let place = CGPoint(x: 22, y: 22)

    /// How far AppKit sets the buttons apart, from before the first move.
    private var pitch: CGFloat?
    private weak var watched: NSButton?
    private var isPlacing = false

    func keep(in window: NSWindow) {
        guard !isPlacing, !window.styleMask.contains(.fullScreen) else { return }
        guard
            let close = window.standardWindowButton(.closeButton),
            let mini = window.standardWindowButton(.miniaturizeButton),
            let zoom = window.standardWindowButton(.zoomButton),
            let bar = close.superview,
            let container = bar.superview
        else { return }
        isPlacing = true
        defer { isPlacing = false }
        if watched !== close {
            watched = close
            watch([close, bar, container], in: window)
        }

        let size = close.frame.size
        let pitch = pitch ?? mini.frame.minX - close.frame.minX
        self.pitch = pitch
        let height = Self.place.y + size.height / 2
        var frame = container.frame
        frame.origin.y = window.frame.height - height
        frame.size.height = height
        if frame != container.frame { container.frame = frame }

        let y = bar.isFlipped ? height - size.height : 0
        for (index, button) in [close, mini, zoom].enumerated() {
            let origin = NSPoint(x: Self.place.x - size.width / 2 + CGFloat(index) * pitch, y: y)
            let now = button.frame.origin
            if abs(now.x - origin.x) > 0.01 || abs(now.y - origin.y) > 0.01 {
                button.setFrameOrigin(origin)
            }
        }
    }

    private func watch(_ views: [NSView], in window: NSWindow) {
        for view in views {
            view.postsFrameChangedNotifications = true
            // At once, on the main thread, where views are laid out: later, the
            // buttons would be seen to jump.
            _ = NotificationCenter.default.addObserver(
                forName: NSView.frameDidChangeNotification,
                object: view,
                queue: nil
            ) { [weak self, weak window] _ in
                MainActor.assumeIsolated {
                    if let window { self?.keep(in: window) }
                }
            }
        }
    }
}

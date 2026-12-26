import AppKit
import SwiftUI

/// Tells whether the window can be seen.
struct WindowSight: NSViewRepresentable {
    let tell: @MainActor (Bool) -> Void

    func makeNSView(context _: Context) -> WindowSightView { WindowSightView() }

    func updateNSView(_ view: WindowSightView, context _: Context) { view.tell = tell }
}

final class WindowSightView: NSView {
    var tell: @MainActor (Bool) -> Void = { _ in }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        center.removeObserver(self)
        guard let window else { return }
        center.addObserver(
            self,
            selector: #selector(sightChanged(_:)),
            name: NSWindow.didChangeOcclusionStateNotification,
            object: window
        )
    }

    @objc private func sightChanged(_: Notification) {
        guard let window else { return }
        tell(window.occlusionState.contains(.visible))
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

import AppKit
import SwiftUI

/// The system's sidebar material: what is behind the window, blurred.
struct Glass: NSViewRepresentable {
    /// The corners of the panel it fills.
    var radius: CGFloat = 0

    func makeNSView(context _: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .sidebar
        view.blendingMode = .behindWindow
        view.state = .followsWindowActiveState
        // A layer's corners don't reach what the window server draws.
        if radius > 0 { view.maskImage = Self.mask(radius) }
        return view
    }

    func updateNSView(_: NSVisualEffectView, context _: Context) {}

    /// A round-cornered box that stretches between its corners.
    private static func mask(_ radius: CGFloat) -> NSImage {
        let side = radius * 2 + 1
        let image = NSImage(size: NSSize(width: side, height: side), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}

/// What the sidebar is on: its colour, lightly, over the system's material, or
/// all of it where the user wants less transparency.
struct SidebarSurface: View {
    var radius: CGFloat = 0

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceTransparency) private var isOpaque

    var body: some View {
        let color = look.theme.color.surface.sidebar
        if isOpaque {
            box(radius).fill(color)
        } else {
            Glass(radius: radius)
                .overlay(box(radius).fill(color.opacity(look.pick(dark: 0.38, light: 0.46))))
        }
    }
}

/// A part of the window that moves it, as its title bar would.
struct DragArea: NSViewRepresentable {
    func makeNSView(context _: Context) -> DragAreaView { DragAreaView() }

    func updateNSView(_: DragAreaView, context _: Context) {}
}

final class DragAreaView: NSView {
    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2 {
            window?.performZoom(nil)
        } else {
            window?.performDrag(with: event)
        }
    }

    /// Also when the press is what brings the window to the front.
    override func acceptsFirstMouse(for _: NSEvent?) -> Bool { true }
}

import AppKit
import SwiftUI

/// Moves the scroll view that it is given.
@MainActor
protocol MovesScroll: AnyObject {
    func hold(_ view: NSScrollView)
    func letGo(of view: NSScrollView?)
}

/// How far something is scrolled sideways. Only its bar reads that: it changes
/// with every frame.
@MainActor
@Observable
final class SidePlace: MovesScroll {
    private(set) var offset: CGFloat = 0
    private(set) var width: CGFloat = 0
    private(set) var shown: CGFloat = 0

    @ObservationIgnored private weak var view: NSScrollView?
    @ObservationIgnored private var watches: [any NSObjectProtocol] = []

    func hold(_ view: NSScrollView) {
        guard view !== self.view else { return }
        stop()
        self.view = view
        guard let page = view.documentView else { return }
        view.contentView.postsBoundsChangedNotifications = true
        // Its bounds don't tell when it gets wider.
        view.contentView.postsFrameChangedNotifications = true
        page.postsFrameChangedNotifications = true
        watches = [
            watch(NSView.boundsDidChangeNotification, of: view.contentView),
            watch(NSView.frameDidChangeNotification, of: view.contentView),
            watch(NSView.frameDidChangeNotification, of: page),
        ]
        look()
    }

    func letGo(of view: NSScrollView?) {
        if view === self.view { stop() }
    }

    /// The user has the bar where this is the first point that shows.
    func move(to offset: CGFloat) {
        guard let view else { return }
        let seen = view.contentView
        seen.scroll(to: NSPoint(x: min(max(offset, 0), max(width - shown, 0)), y: seen.bounds.minY))
        view.reflectScrolledClipView(seen)
    }

    private func stop() {
        for watch in watches { NotificationCenter.default.removeObserver(watch) }
        (watches, view) = ([], nil)
    }

    private func watch(_ name: Notification.Name, of view: NSView) -> any NSObjectProtocol {
        NotificationCenter.default.addObserver(forName: name, object: view, queue: nil) { [weak self] _ in
            MainActor.assumeIsolated { self?.look() }
        }
    }

    private func look() {
        guard let view else { return }
        let seen = view.contentView.bounds
        let whole = view.documentView?.frame.width ?? 0
        if offset != seen.minX { offset = seen.minX }
        if shown != seen.width { shown = seen.width }
        if width != whole { width = whole }
    }
}

/// The app's own thin bar at the lower edge of what scrolls sideways. It shows
/// under the pointer, which can take it.
struct SideBar: ViewModifier {
    let place: SidePlace

    @State private var isHovered = false
    @State private var isHeld = false

    func body(content: Content) -> some View {
        content
            .overlay(alignment: .bottomLeading) {
                if isHovered || isHeld { SideThumb(place: place, isHeld: $isHeld) }
            }
            .onHover { isHovered = $0 }
    }
}

private struct SideThumb: View {
    let place: SidePlace
    @Binding var isHeld: Bool

    var body: some View {
        Thumb(
            offset: place.offset, height: place.width, shown: place.shown, isHeld: $isHeld, to: place.move,
            axis: .horizontal
        )
    }
}

/// What scrolls to the side. It is as high as its content, and the window hands
/// the wheel's other way on (`passesOn`).
struct SidewaysScroll<Content: View>: View {
    @ViewBuilder let content: Content

    @State private var place = SidePlace()

    var body: some View {
        ScrollView(.horizontal) {
            content.background(HoldsScroll(scroll: place))
        }
        .scrollIndicators(.never)
        .fixedSize(horizontal: false, vertical: true)
        .modifier(SideBar(place: place))
    }
}

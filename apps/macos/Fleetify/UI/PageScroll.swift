import AppKit
import Observation
import SwiftUI

/// Calls `step` in every frame, with the seconds that passed since the last one,
/// until it says that there is no more to do.
@MainActor
final class Frames {
    private let step: (Double) -> Bool
    private var timer: Timer?
    private var last = 0.0

    init(_ step: @escaping (Double) -> Bool) { self.step = step }

    func start() {
        guard timer == nil else { return }
        last = CACurrentMediaTime()
        let timer = Timer(timeInterval: 1 / 60, repeats: true) { [weak self] timer in
            // One that nobody holds any more ends itself.
            guard let self else { return timer.invalidate() }
            MainActor.assumeIsolated { self.go() }
        }
        // Also while the user scrolls or selects.
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    private func go() {
        let now = CACurrentMediaTime()
        let passed = min(max(now - last, 0.001), 0.1)
        last = now
        guard !step(passed) else { return }
        timer?.invalidate()
        timer = nil
    }
}

/// Where a page is scrolled to. Only what shows that reads it: it changes with
/// every frame.
@MainActor
@Observable
final class PagePlace {
    fileprivate(set) var offset: CGFloat = 0
    fileprivate(set) var height: CGFloat = 0
    fileprivate(set) var shown: CGFloat = 0
}

/// How a page of messages scrolls: it stays at its end while it grows there,
/// unless the user went away from it. SwiftUI can't be told that much, so this
/// works on the scroll view that SwiftUI makes for the page.
@MainActor
final class PageScroll: MovesScroll {
    /// The space of the whole page, from its top left.
    nonisolated static let space = "page"

    /// Farther than this from the end, the user is away from it.
    private static let away: CGFloat = 80
    /// Closer than this to the start, `nearStart` is called.
    private static let near: CGFloat = 200
    /// How much of the way is made in a 60th of a second.
    private static let followRate = 0.16
    private static let revealRate = 0.2

    let place = PagePlace()
    /// Whether the page is being written to at its end.
    var isGrowing = false { didSet { if isGrowing { frames.start() } } }
    private(set) var isAway: Bool
    /// The user came near the start of the page.
    var nearStart: () -> Void = {}

    /// The user has the bar: nothing else moves the page.
    var isHeld = false

    private let startsAtEnd: Bool
    private let staysAtEnd: Bool
    private weak var view: NSScrollView?
    private var watches: [any NSObjectProtocol] = []
    private var width: CGFloat = 0
    private var isOwnMove = false
    /// Until when the user has the page, and nothing else moves it.
    private var heldUntil = 0.0
    /// For how long yet the page goes to its end at once as its height changes.
    private var ends = 0.0
    /// For how long yet what the page grows by is above what shows.
    private var growsAboveFor = 0.0
    private var revealed: Revealed?
    /// Where it is on its way to.
    private var goal: CGFloat?
    private lazy var frames = Frames { [weak self] in self?.goOn($0) ?? false }

    /// One that doesn't start at its end begins at its top, and only stays at the
    /// end once the user is there, or never.
    init(startsAtEnd: Bool = true, staysAtEnd: Bool = true) {
        self.startsAtEnd = startsAtEnd
        self.staysAtEnd = staysAtEnd
        isAway = !startsAtEnd
    }

    /// What was just opened, which is brought into view as it unfolds.
    private struct Revealed {
        let key: String
        let until: Double
        var frame: CGRect?
    }

    private var now: Double { CACurrentMediaTime() }

    private var most: CGFloat { max(0, place.height - place.shown) }

    /// Whether the end needn't stay in sight there.
    private func isFar(at offset: CGFloat) -> Bool { !staysAtEnd || most - offset > Self.away }

    // MARK: The scroll view

    /// Moves `view` from now on, in place of the one before.
    func hold(_ view: NSScrollView) { take(view) }

    /// `view` goes away. A page that is drawn anew elsewhere is there before the
    /// one it was goes: that one takes nothing from it.
    func letGo(of view: NSScrollView?) {
        if view === self.view { take(nil) }
    }

    private func take(_ view: NSScrollView?) {
        guard view !== self.view else { return }
        for watch in watches { NotificationCenter.default.removeObserver(watch) }
        watches = []
        self.view = view
        guard let view, let page = view.documentView else { return }
        view.contentView.postsBoundsChangedNotifications = true
        page.postsFrameChangedNotifications = true
        // At once, on the main thread, where views are laid out: later, the page
        // would be seen to jump.
        watches = [
            watch(NSView.boundsDidChangeNotification, of: view.contentView) { $0.moved() },
            watch(NSView.frameDidChangeNotification, of: page) { $0.resized() },
        ]
        resized()
        if startsAtEnd { goToEnd(for: 0.5) }
    }

    private func watch(
        _ name: Notification.Name,
        of view: NSView,
        _ action: @escaping @MainActor (PageScroll) -> Void
    ) -> any NSObjectProtocol {
        NotificationCenter.default.addObserver(forName: name, object: view, queue: nil) { [weak self] _ in
            MainActor.assumeIsolated {
                if let self { action(self) }
            }
        }
    }

    /// How far down the page the first point is that shows.
    private var offset: CGFloat {
        guard let view, let page = view.documentView else { return 0 }
        let seen = view.contentView.bounds
        return page.isFlipped ? seen.minY : page.frame.height - seen.maxY
    }

    func move(to offset: CGFloat) {
        guard let view, let page = view.documentView else { return }
        let offset = min(max(offset, 0), most)
        let clip = view.contentView
        let y = page.isFlipped ? offset : page.frame.height - offset - clip.bounds.height
        isOwnMove = true
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: y))
        view.reflectScrolledClipView(clip)
        isOwnMove = false
        place.offset = self.offset
    }

    /// The page was scrolled, or its place has another height.
    private func moved() {
        guard let view else { return }
        let shown = view.contentView.bounds.height
        if abs(shown - place.shown) > 0.5 {
            place.shown = shown
            place.offset = offset
            if startsAtEnd, most - place.offset < 1 { isAway = false }
            // The end stays in sight.
            if !isAway { move(to: most) }
            return
        }
        let (before, offset) = (place.offset, offset)
        guard !isOwnMove, abs(offset - before) > 0.1 else { return }
        place.offset = offset
        heldUntil = now + 0.25
        (revealed, goal) = (nil, nil)
        isAway = isFar(at: offset)
        if isGrowing { frames.start() }
        if offset < before, offset < Self.near { nearStart() }
    }

    /// The page has another size.
    private func resized() {
        guard let view, let page = view.documentView else { return }
        let grown = page.frame.height - place.height
        let isOtherWidth = abs(page.frame.width - width) > 0.5
        width = page.frame.width
        place.height = page.frame.height
        place.shown = view.contentView.bounds.height
        if growsAboveFor > 0, grown != 0 {
            growsAboveFor = 0
            move(to: place.offset + grown)
            return
        }
        guard !isAway else {
            place.offset = offset
            // It got so much shorter, or its place so much higher, that its end is
            // in sight again.
            if startsAtEnd, most - place.offset < 1 { isAway = false }
            return
        }
        if isOtherWidth || ends > 0 {
            move(to: most)
        } else if isGrowing {
            frames.start()
        }
    }

    // MARK: What moves it

    /// Goes to the end and stays there, for so many seconds whatever the page
    /// grows by: what changed is laid out after this.
    func goToEnd(for seconds: Double = 0.15) {
        isAway = false
        ends = max(ends, seconds)
        frames.start()
        move(to: most)
    }

    /// Keeps what shows where it is while the page grows above it.
    func growsAbove() {
        growsAboveFor = 0.15
        frames.start()
    }

    /// Goes there on a short way.
    func go(to offset: CGFloat) {
        goal = offset
        frames.start()
    }

    /// The same for the user, who may leave the end that way.
    func leave(to offset: CGFloat) {
        isAway = isFar(at: offset)
        go(to: offset)
    }

    /// The user has the bar where this is the first point that shows.
    func hold(at offset: CGFloat) {
        (revealed, goal) = (nil, nil)
        heldUntil = now + 0.25
        let before = place.offset
        move(to: offset)
        isAway = isFar(at: place.offset)
        if place.offset < before, place.offset < Self.near { nearStart() }
    }

    /// Moves as the user has it.
    func move(by way: CGFloat) {
        let before = place.offset
        move(to: before + way)
        isAway = isFar(at: place.offset)
        if place.offset < before, place.offset < Self.near { nearStart() }
    }

    /// Brings what was just opened into view, for as long as it unfolds.
    func reveal(_ key: String) {
        revealed = Revealed(key: key, until: now + 0.65)
        frames.start()
    }

    /// Tells where on the page something is that can be opened.
    func placed(_ key: String, at frame: CGRect) {
        if revealed?.key == key { revealed?.frame = frame }
    }

    private func goOn(_ passed: Double) -> Bool {
        // A frame counts for no more than this, however long it took to lay out
        // what is new: only the time in which nothing more came is over.
        let step = min(passed, 1 / 30)
        ends = max(ends - step, 0)
        growsAboveFor = max(growsAboveFor - step, 0)
        return follow(passed) || ends > 0 || growsAboveFor > 0
    }

    /// Moves the page a little, and says whether there is more to do.
    private func follow(_ passed: Double) -> Bool {
        let isStill = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        func part(_ rate: Double) -> CGFloat { isStill ? 1 : 1 - pow(1 - rate, passed * 60) }
        if let goal {
            let rest = min(max(goal, 0), most) - place.offset
            guard abs(rest) > 0.5 else {
                self.goal = nil
                return isGrowing && !isAway
            }
            move(to: place.offset + (abs(rest) < 2 ? rest : rest * part(Self.revealRate)))
            return true
        }
        if let revealed {
            guard now < revealed.until else {
                self.revealed = nil
                return isGrowing && !isAway
            }
            if let frame = revealed.frame {
                let below = frame.maxY - (place.offset + place.shown - 28)
                // Its own start stays in sight, below the header.
                let room = frame.minY - (place.offset + 84)
                let way = min(below, room)
                if way > 0 { move(to: place.offset + way * part(Self.revealRate)) }
            }
            return true
        }
        guard isGrowing, !isAway else { return false }
        guard !isHeld, now >= heldUntil else { return true }
        let rest = most - place.offset
        guard rest > 0.5 else { return false }
        move(to: place.offset + (rest < 8 ? rest : rest * part(Self.followRate)))
        return true
    }
}

/// The app's own thin bar beside a page.
struct PageThumb: View {
    let scroll: PageScroll

    @State private var isHeld = false

    var body: some View {
        let place = scroll.place
        Thumb(offset: place.offset, height: place.height, shown: place.shown, isHeld: $isHeld, to: scroll.hold)
            .onChange(of: isHeld) { scroll.isHeld = $1 }
            .onDisappear { scroll.isHeld = false }
    }
}

/// The bar of something that shows this much of its height, or of its width along
/// the other `axis`, from `offset` on. The pointer can take it.
struct Thumb: View {
    let offset: CGFloat
    let height: CGFloat
    let shown: CGFloat
    @Binding var isHeld: Bool
    let to: @MainActor (CGFloat) -> Void
    var axis = Axis.vertical

    @State private var isHovered = false
    /// What the offset was when the pointer took it.
    @State private var taken: CGFloat?
    @Environment(\.look) private var look

    var body: some View {
        if height > shown + 1, shown > 0 {
            let isBeside = axis == .vertical
            let thumb = max(isBeside ? 24 : 18, shown * shown / height)
            let most = height - shown
            let start = min(max(offset / most, 0), 1) * (shown - thumb)
            Capsule()
                .fill(isHovered || isHeld ? look.low : look.theme.color.border.strong)
                .frame(width: isBeside ? 4 : thumb, height: isBeside ? thumb : 4)
                .contentShape(Rectangle())
                .onHover { isHovered = $0 }
                .gesture(
                    // Not in its own space, which goes along.
                    DragGesture(minimumDistance: 0, coordinateSpace: .global)
                        .onChanged { drag in
                            let from = taken ?? offset
                            (taken, isHeld) = (from, true)
                            let way = isBeside ? drag.translation.height : drag.translation.width
                            to(from + way * most / max(shown - thumb, 1))
                        }
                        .onEnded { _ in (taken, isHeld) = (nil, false) }
                )
                .offset(x: isBeside ? 0 : start, y: isBeside ? start : 0)
                .accessibilityHidden(true)
        }
    }
}

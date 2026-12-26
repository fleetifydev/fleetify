import FleetifyCore
import Observation
import SwiftUI

/// The way from the first set-up into the app (`onboarding/entry-lockup.tsx`): the
/// lockup, which the set-up left in the middle of the window, goes to its place on
/// Fleet's page, and the page builds up around it. Over another page it fades
/// where it is.
@MainActor
@Observable
final class WayIn {
    /// How much larger the lockup is in the middle than on the set-up.
    static let larger: CGFloat = 1.45

    /// How long it rests there, and how long at the most it waits for the page.
    private static let rests: TimeInterval = 0.5
    private static let waits: TimeInterval = 4
    fileprivate static let settles: TimeInterval = 0.72
    fileprivate static let clears: TimeInterval = 0.36

    /// Fleet's page that has a place for it: the empty map, or one with agents.
    enum Page { case empty, map }

    enum Place: Equatable {
        case unknown
        case on(Page, at: CGRect)
        case nowhere
    }

    /// Where it goes, in the window.
    private(set) var place = Place.unknown
    /// It goes there, and the page builds up.
    private(set) var isBuilding = false
    /// It is there: from here on it is the page's own.
    private(set) var hasLanded = false

    /// Says that `page` has its place at `frame`. While it is on its way there,
    /// that may still move.
    func lands(on page: Page, at frame: CGRect) {
        if case .on(page, _) = place, !hasLanded { place = .on(page, at: frame) } else if !isBuilding {
            place = .on(page, at: frame)
        }
    }

    /// Says that the page has none.
    func landsNowhere() { if !isBuilding { place = .nowhere } }

    /// Goes the whole way. It is over after this.
    func go() async {
        let start = ContinuousClock.now
        while place == .unknown || start.duration(to: .now) < .seconds(Self.rests) {
            if start.duration(to: .now) >= .seconds(Self.waits) { break }
            guard await rest(0.03) else { return }
        }
        // What moves has to be drawn once before it does.
        guard await rest(0.1) else { return }
        isBuilding = true
        guard case .on(let page, _) = place else {
            _ = await rest(1.25)
            return
        }
        guard await rest(Self.settles) else { return }
        hasLanded = true
        _ = await rest(page == .empty ? 1.9 : 0.56)
    }

    /// The page builds up from the lockup, and not at once.
    fileprivate var isFromLockup: Bool { if case .on(.empty, _) = place { true } else { false } }

    /// A part of the window that comes in, or how far one moves as it does.
    enum Part {
        case sidebar, header, composer, composerRise, wires, title, words
        case item(Int), itemMove(Int)

        /// After how long it begins, how long it takes, and how.
        fileprivate func comes(fromLockup: Bool) -> Animation {
            let fades = Motion.Easing.emphasized
            let moves = Motion.Easing.glide
            return switch self {
            case .sidebar, .header:
                fromLockup ? fades.animation(0.6).delay(1.45) : fades.animation(0.5).delay(0.6)
            case .composer: fades.animation(0.42).delay(fromLockup ? 1.35 : 0.53)
            case .composerRise: moves.animation(0.6).delay(fromLockup ? 1.35 : 0.53)
            case .wires: Motion.Easing.standard.animation(0.9).delay(0.5)
            case .title: fades.animation(0.45).delay(0.85)
            case .item(let nth): fades.animation(0.45).delay(0.85 + 0.08 * Double(nth))
            case .itemMove(let nth): moves.animation(0.7).delay(0.85 + 0.08 * Double(nth))
            case .words: fades.animation(0.6).delay(1.15)
            }
        }
    }
}

extension View {
    /// Has this part fade in on the way in from the set-up. Without one it is
    /// there.
    func comes(as part: WayIn.Part, on way: WayIn?) -> some View {
        comes(as: part, on: way) { content, isThere in content.opacity(isThere ? 1 : 0) }
    }

    /// Has `change` move it as it comes in.
    func comes<Changed: View>(
        as part: WayIn.Part, on way: WayIn?,
        @ViewBuilder change: @escaping (PlaceholderContentView<Self>, Bool) -> Changed
    ) -> some View {
        let isThere = way?.isBuilding ?? true
        let comes = way.flatMap { $0.isBuilding ? part.comes(fromLockup: $0.isFromLockup) : nil }
        return animation(comes) { change($0, isThere) }
    }

    /// Has the lockup land here, and this take its place once it is there.
    func landingPlace(of way: WayIn?, on page: WayIn.Page) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { way?.lands(on: page, at: $0) }
            .opacity(way?.hasLanded ?? true ? 1 : 0)
    }
}

// MARK: The lockup on its way

/// How large the parts of the lockup are.
struct LockupSize {
    var mark: CGFloat
    var name: CGFloat

    static let setUp = LockupSize(mark: 18, name: 15)
    /// On a map with agents (`FleetHubView`).
    static let map = LockupSize(mark: 30, name: 21)

    func times(_ scale: CGFloat) -> Self { Self(mark: mark * scale, name: name * scale) }
}

/// The lockup `along` the way between two places.
struct FlyingLockup: View, Animatable {
    struct Stop {
        let size: LockupSize
        /// Where its middle is.
        let at: CGPoint
    }

    var along: CGFloat
    let from: Stop
    let to: Stop

    nonisolated var animatableData: CGFloat {
        get { along }
        set { along = newValue }
    }

    var body: some View {
        func between(_ from: CGFloat, _ to: CGFloat) -> CGFloat { from + (to - from) * along }
        return Lockup(mark: between(from.size.mark, to.size.mark), name: between(from.size.name, to.size.name))
            .fixedSize()
            .position(x: between(from.at.x, to.at.x), y: between(from.at.y, to.at.y))
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// What lies over the app on the way in: its ground, which clears as the page
/// begins to build up.
struct WayInVeil: View {
    let way: WayIn

    @Environment(\.look) private var look

    var body: some View {
        GeometryReader { window in
            look.theme.color.surface.page
            WindowLight(window: window.size)
        }
        .clears(on: way)
        .allowsHitTesting(false)
    }
}

/// The lockup on the way in.
struct WayInLockup: View {
    let way: WayIn

    var body: some View {
        GeometryReader { window in
            let frame = window.frame(in: .global)
            let middle = CGPoint(x: frame.width / 2, y: frame.height / 2)
            let start = FlyingLockup.Stop(size: .setUp.times(WayIn.larger), at: middle)
            if case .on(let page, let place) = way.place {
                let size: LockupSize = page == .empty ? .setUp : .map
                let at = CGPoint(x: place.midX - frame.minX, y: place.midY - frame.minY)
                FlyingLockup(
                    along: way.isBuilding ? 1 : 0, from: start,
                    to: FlyingLockup.Stop(size: size.times(place.height / size.mark), at: at)
                )
                .animation(Motion.Easing.glide.animation(WayIn.settles), value: way.isBuilding)
                .opacity(way.hasLanded ? 0 : 1)
            } else {
                FlyingLockup(along: 0, from: start, to: start).clears(on: way)
            }
        }
        .allowsHitTesting(false)
    }
}

extension View {
    /// Has it go as the page begins to build up.
    fileprivate func clears(on way: WayIn) -> some View {
        opacity(way.isBuilding ? 0 : 1)
            .animation(Motion.Easing.emphasized.animation(WayIn.clears), value: way.isBuilding)
    }
}

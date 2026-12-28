import FleetifyCore
import SwiftUI

/// The app's one window: the screens before the app over their light, or the app.
struct LaunchView: View {
    let launch: LaunchModel

    @Environment(\.look) private var look
    @Environment(\.openWindow) private var openWindow
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        ZStack {
            if launch.screen == .main, let app = launch.app {
                Shell(model: app).id(ObjectIdentifier(app))
                if let way = app.wayIn { WayInVeil(way: way) }
            }
            if launch.hasLight { light }
            if launch.screen == .main, let way = launch.app?.wayIn { WayInLockup(way: way) }
            if let setUp = launch.setUp {
                SetUpView(setUp: setUp) { launch.enterFleet(reduceMotion: reduceMotion) }
            }
            if let isLaunch = launch.welcome {
                WelcomeView(launch: launch, isLaunch: isLaunch && !reduceMotion)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(MainWindow(model: launch.screen == .main ? launch.app : nil, setUp: launch.setUp, isLarge: launch.isLarge))
        .ignoresSafeArea()
        .onAppear { launch.openWindow = { openWindow(id: MainWindow.id) } }
    }

    /// It lies over the app at first, and goes once that had a moment to draw.
    private var light: some View {
        let isOver = launch.screen == .main
        let goes = Motion.Easing.standard.animation(LaunchModel.fades).delay(launch.rests)
        return ZStack {
            look.theme.color.surface.page
            Backdrop()
        }
        .opacity(isOver ? 0 : 1)
        .animation(reduceMotion || !isOver ? nil : goes, value: isOver)
        .allowsHitTesting(!isOver)
        .accessibilityHidden(true)
    }
}

/// The light behind the screens before the app
/// (`onboarding/onboarding-backdrop.tsx`): three soft pools of it, which drift
/// slowly from side to side.
private struct Backdrop: View {
    /// A pool. Lengths are in hundredths of the window's longer side.
    private struct Pool {
        let across: CGFloat
        /// The place in the window that it is at, and how far its middle is from
        /// that.
        let corner: UnitPoint
        let middle: CGPoint
        let strength: Double
        /// How long it takes one way, and where it goes from and to.
        let takes: Double
        let from: (away: CGPoint, scale: CGFloat)
        let to: (away: CGPoint, scale: CGFloat)
    }

    private static let pools = [
        Pool(
            across: 95, corner: .topLeading, middle: CGPoint(x: -0.5, y: 7.5), strength: 0.16, takes: 24,
            from: (.zero, 1), to: (CGPoint(x: 38, y: 10), 1.12)
        ),
        Pool(
            across: 85, corner: .bottomTrailing, middle: CGPoint(x: 1.5, y: -0.5), strength: 0.13, takes: 30,
            from: (.zero, 1.08), to: (CGPoint(x: -36, y: -12), 0.94)
        ),
        // A faint one that crosses behind the content.
        Pool(
            across: 60, corner: .center, middle: .zero, strength: 0.035, takes: 19,
            from: (CGPoint(x: -22, y: 4), 1), to: (CGPoint(x: 22, y: -4), 1)
        ),
    ]

    @State private var since = Date.now
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: reduceMotion)) { time in
            let seconds = reduceMotion ? nil : time.date.timeIntervalSince(since)
            Canvas { context, size in
                for (nth, pool) in Self.pools.enumerated() {
                    let color = nth == 2 ? look.theme.color.text.page : look.theme.color.brand
                    let place = Self.place(of: pool, after: seconds, in: size)
                    let fades = Gradient(colors: [color.opacity(pool.strength), color.opacity(0)])
                    let middle = CGPoint(x: place.midX, y: place.midY)
                    context.fill(
                        Path(ellipseIn: place),
                        with: .radialGradient(fades, center: middle, startRadius: 0, endRadius: place.width / 2)
                    )
                }
            }
        }
        .allowsHitTesting(false)
    }

    private static func place(of pool: Pool, after seconds: Double?, in window: CGSize) -> CGRect {
        var (away, scale) = (CGPoint.zero, CGFloat(1))
        if let seconds {
            // There and back again.
            let round = (seconds / pool.takes).truncatingRemainder(dividingBy: 2)
            let along = CGFloat(UnitCurve.easeInOut.value(at: 1 - abs(1 - round)))
            func between(_ from: CGFloat, _ to: CGFloat) -> CGFloat { from + (to - from) * along }
            away = CGPoint(
                x: between(pool.from.away.x, pool.to.away.x), y: between(pool.from.away.y, pool.to.away.y)
            )
            scale = between(pool.from.scale, pool.to.scale)
        }
        let unit = max(window.width, window.height) / 100
        let across = unit * pool.across * scale
        let x: CGFloat = window.width * pool.corner.x + unit * (pool.middle.x + away.x)
        let y: CGFloat = window.height * pool.corner.y + unit * (pool.middle.y + away.y)
        return CGRect(x: x - across / 2, y: y - across / 2, width: across, height: across)
    }
}

/// Says that the system's keychain didn't take the sign-in
/// (`layout/keychain-warning-banner.tsx`).
struct NotKeptBar: View {
    let launch: LaunchModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Icon(.circleAlert, 14).foregroundStyle(look.theme.color.error.text)
            Paragraph(LaunchModel.texts.notKept, 12)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            Press("Dismiss", radius: 7, ring: .own) {
                launch.readNotKept()
            } content: { isHovered in
                Line("Dismiss", 11.5, .medium)
                    .foregroundStyle(isHovered ? look.high : look.med)
                    .padding(.horizontal, 11)
                    .frame(height: 26)
                    .background(box(7).fill(look.srf.opacity(isHovered ? 1 : 0)))
                    .overlay(box(7).strokeBorder(look.cardLine, lineWidth: 1))
                    .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
            }
            .fixedSize()
        }
        .padding(EdgeInsets(top: 6, leading: 12, bottom: 6, trailing: 6))
        .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.line)
        .padding(EdgeInsets(top: 8, leading: 8, bottom: 0, trailing: 8))
    }
}

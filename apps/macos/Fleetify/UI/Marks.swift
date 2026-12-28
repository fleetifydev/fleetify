import AppKit
import SwiftUI

/// The ring that turns while something works (`ui/spinner.tsx`). Core Animation
/// turns it, so the app has nothing to do for it.
struct Spinner: NSViewRepresentable {
    let size: CGFloat
    let stroke: CGFloat
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context: Context) -> SpinnerView { SpinnerView() }

    func updateNSView(_ view: SpinnerView, context: Context) {
        view.show(size: size, stroke: stroke, color: NSColor(color), turns: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: SpinnerView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

/// Lucide's turning arc (`Loader2` with `animate-spin`), drawn as its icons are.
struct Loader: NSViewRepresentable {
    let size: CGFloat
    let stroke: CGFloat
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> SpinnerView { SpinnerView(part: 0.8, ring: 0, period: 1) }

    func updateNSView(_ view: SpinnerView, context _: Context) {
        let unit = size / 24
        view.show(size: size, stroke: stroke * unit, inset: 3 * unit, color: NSColor(color), turns: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: SpinnerView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

final class SpinnerView: NSView {
    /// How strong the ring under the arc is, and how long a turn takes.
    private let strength: CGFloat
    private let period: Double
    private let ring = CAShapeLayer()
    private let arc = CAShapeLayer()
    private var turns = false

    /// The arc is `part` of the way around.
    init(part: CGFloat = 0.28, ring strength: CGFloat = 0.18, period: Double = 0.9) {
        self.strength = strength
        self.period = period
        super.init(frame: .zero)
        wantsLayer = true
        for part in [ring, arc] {
            part.fillColor = nil
            layer?.addSublayer(part)
        }
        arc.lineCap = .round
        arc.strokeEnd = part
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    /// The middle of its line is `inset` from the edge; without one its outside
    /// is on it.
    func show(size: CGFloat, stroke: CGFloat, inset: CGFloat? = nil, color: NSColor, turns: Bool) {
        let around = CGRect(x: 0, y: 0, width: size, height: size)
        let inset = inset ?? stroke / 2
        let path = CGPath(ellipseIn: around.insetBy(dx: inset, dy: inset), transform: nil)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for part in [ring, arc] {
            part.bounds = around
            part.position = CGPoint(x: size / 2, y: size / 2)
            part.path = path
            part.lineWidth = stroke
        }
        ring.strokeColor = color.withAlphaComponent(color.alphaComponent * strength).cgColor
        arc.strokeColor = color.cgColor
        CATransaction.commit()
        self.turns = turns
        turn()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A layer forgets its animations when it leaves a window.
        turn()
    }

    private func turn() {
        guard turns, window != nil else {
            arc.removeAnimation(forKey: "turn")
            return
        }
        guard arc.animation(forKey: "turn") == nil else { return }
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = 0
        turn.toValue = -2 * Double.pi
        turn.duration = period
        turn.repeatCount = .infinity
        arc.add(turn, forKey: "turn")
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

/// Fleet's icon: Fleetify's mark drawn as lines, the weight of the other icons.
/// Its three bars ease in and out one after another while an agent works; the
/// pointer over its row sends one wave through them.
struct FleetGlyph: NSViewRepresentable {
    let size: CGFloat
    let color: Color
    let isWorking: Bool
    let isHovered: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context: Context) -> FleetGlyphView { FleetGlyphView() }

    func updateNSView(_ view: FleetGlyphView, context: Context) {
        let motion: FleetGlyphView.Motion =
            if reduceMotion {
                .still
            } else if isWorking {
                .underway
            } else {
                isHovered ? .wave : .still
            }
        view.show(size: size, color: NSColor(color), motion: motion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: FleetGlyphView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

final class FleetGlyphView: NSView {
    enum Motion {
        case still, underway, wave
    }

    /// Where each bar ends and how far down it is, on a grid of 24. All start at 4.
    private static let bars: [(end: CGFloat, y: CGFloat)] = [(20, 5.5), (14, 12), (9.5, 18.5)]

    private let lines = bars.map { _ in CAShapeLayer() }
    private var motion = Motion.still

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        for line in lines {
            line.fillColor = nil
            line.lineCap = .round
            // It draws back towards its left end.
            line.anchorPoint = CGPoint(x: 0, y: 0.5)
            layer?.addSublayer(line)
        }
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(size: CGFloat, color: NSColor, motion: Motion) {
        let scale = size / 24
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (line, bar) in zip(lines, Self.bars) {
            let length = (bar.end - 4) * scale
            let path = CGMutablePath()
            path.move(to: .zero)
            path.addLine(to: CGPoint(x: length, y: 0))
            line.path = path
            line.bounds = CGRect(x: 0, y: 0, width: length, height: 0)
            line.position = CGPoint(x: 4 * scale, y: size - bar.y * scale)
            line.lineWidth = 2.1 * scale
            line.strokeColor = color.cgColor
        }
        CATransaction.commit()
        guard motion != self.motion else { return }
        self.motion = motion
        move()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A wave that is over doesn't come again.
        if motion == .underway { move() }
    }

    private func move() {
        for line in lines { line.removeAnimation(forKey: "move") }
        guard window != nil, motion != .still else { return }
        let isUnderway = motion == .underway
        let curve =
            isUnderway
            ? CAMediaTimingFunction(controlPoints: 0.45, 0, 0.55, 1)
            : CAMediaTimingFunction(controlPoints: 0.3, 1.3, 0.5, 1)
        let now = CACurrentMediaTime()
        for (index, line) in lines.enumerated() {
            let move = CAKeyframeAnimation(keyPath: "transform.scale.x")
            move.values = isUnderway ? [1, 0.62, 1] : [1, 0.45, 1]
            move.keyTimes = isUnderway ? [0, 0.45, 1] : [0, 0.4, 1]
            move.timingFunctions = [curve, curve]
            move.duration = isUnderway ? 2.2 : 0.62
            move.repeatCount = isUnderway ? .infinity : 1
            move.beginTime = now + Double(index) * (isUnderway ? 0.22 : 0.06)
            line.add(move, forKey: "move")
        }
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

/// Hides and shows the sidebar: a wide window with a short bar at its left, the
/// proportions of the window buttons' row.
struct SidebarGlyph: View {
    var body: some View {
        let scale: CGFloat = 19 / 24
        let pen = StrokeStyle(lineWidth: 1.6 * scale, lineCap: .round)
        ZStack(alignment: .topLeading) {
            box(3.75 * scale)
                .stroke(style: pen)
                .frame(width: 18.5 * scale, height: 14 * scale)
                .offset(x: 2.75 * scale, y: 5 * scale)
            Path { path in
                path.move(to: CGPoint(x: 8 * scale, y: 9 * scale))
                path.addLine(to: CGPoint(x: 8 * scale, y: 15 * scale))
            }
            .stroke(style: pen)
        }
        .frame(width: 19, height: 19, alignment: .topLeading)
    }
}

/// Fleetify's mark: three lines (`brand/logo-mark.tsx`), in the colour of the
/// text around it.
struct LogoMark: View {
    let size: CGFloat
    /// How strong each of its lines is.
    var seen: [Double] = [1, 0.85, 0.7]

    var body: some View {
        let scale = size / 24
        ZStack(alignment: .topLeading) {
            line(18, y: 4, scale).opacity(seen[0])
            line(11, y: 10.5, scale).opacity(seen[1])
            line(7, y: 17, scale).opacity(seen[2])
        }
        .frame(width: size, height: size, alignment: .topLeading)
        .accessibilityHidden(true)
    }

    private func line(_ width: CGFloat, y: CGFloat, _ scale: CGFloat) -> some View {
        Capsule()
            .frame(width: width * scale, height: 3 * scale)
            .offset(x: 3 * scale, y: y * scale)
    }
}

/// An icon that goes round while something goes on, once in as many seconds as
/// it `takes`.
struct GoingRound: View {
    let icon: Glyph
    let size: CGFloat
    let takes: Double

    @State private var start = Date.now
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            Icon(icon, size)
        } else {
            TimelineView(.animation) { time in
                let turns = time.date.timeIntervalSince(start) / takes
                Icon(icon, size).rotationEffect(.degrees(360 * turns.truncatingRemainder(dividingBy: 1)))
            }
        }
    }
}

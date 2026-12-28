import AppKit
import FleetifyCore
import SwiftUI

/// The button before the field (`chat/presence.tsx`): its mark says what the
/// agent is at. It opens a card of what the agent does and did.
struct PresenceButton: View {
    let composer: ComposerModel

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let title = "The agent: what it's doing and has done"
        let presence = composer.state.presence
        let isOpen = composer.open == .agent
        Press(title, radius: 7, ring: .soft, hint: isOpen ? nil : title) {
            composer.turn(.agent)
        } content: { isHovered in
            let isOn = isOpen || isHovered
            PresenceMark(
                composer: composer,
                presence: presence,
                color: presence == .asks ? rgb(0xe2ac48) : isOn ? look.high : look.med,
                isStill: reduceMotion
            )
            .frame(width: 28, height: 28)
            .background(box(7).fill(look.ink(isOn ? 0.07 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isOn)
        }
        .opens(.agent, in: composer)
    }
}

struct PresenceMark: NSViewRepresentable {
    /// Whose keys stir it, if any do.
    let composer: ComposerModel?
    let presence: ComposerPresence
    let color: Color
    let isStill: Bool
    var size = PresenceMarkView.size

    func makeNSView(context _: Context) -> PresenceMarkView {
        let view = PresenceMarkView(size: size)
        composer?.mark = view
        return view
    }

    func updateNSView(_ view: PresenceMarkView, context _: Context) {
        view.show(presence, color: NSColor(color), isStill: isStill)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: PresenceMarkView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

/// Three lines that breathe, stir with the keys, and go in and out while the
/// agent works. Core Animation moves them, so the app has nothing to do for it.
final class PresenceMarkView: NSView {
    static let size: CGFloat = 18
    /// How far down each line is, how long and how strong, on a grid of 24. All
    /// start at 3 and are 3 high.
    private static let parts: [(top: CGFloat, length: CGFloat, opacity: Float)] = [
        (4, 18, 1), (10.5, 11, 0.8), (17, 7, 0.6),
    ]
    /// How far each reaches out with a key.
    private static let stirs: [Double] = [1.08, 1.3, 1.5]
    private static let scale = "transform.scale.x"
    /// It goes a little too far and comes back.
    private static let spring = CAMediaTimingFunction(controlPoints: 0.3, 1.3, 0.5, 1)
    private static let easeInOut = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)

    private let lines = parts.map { _ in CALayer() }
    private var presence = ComposerPresence.idle
    private var isStill = false

    init(size: CGFloat) {
        super.init(frame: .zero)
        wantsLayer = true
        let grid = size / 24
        for (line, part) in zip(lines, Self.parts) {
            // It draws back towards its left end.
            line.anchorPoint = CGPoint(x: 0, y: 0.5)
            line.bounds = CGRect(x: 0, y: 0, width: part.length * grid, height: 3 * grid)
            line.position = CGPoint(x: 3 * grid, y: size - (part.top + 1.5) * grid)
            line.cornerRadius = 1.5 * grid
            line.opacity = part.opacity
            layer?.addSublayer(line)
        }
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(_ presence: ComposerPresence, color: NSColor, isStill: Bool) {
        CATransaction.begin()
        CATransaction.setAnimationDuration(0.4)
        for line in lines { line.backgroundColor = color.cgColor }
        CATransaction.commit()
        guard presence != self.presence || isStill != self.isStill else { return }
        (self.presence, self.isStill) = (presence, isStill)
        move()
        if presence == .done, !isStill, window != nil { settle() }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A layer forgets its animations when it leaves a window.
        move()
    }

    /// Has the lines go in and out for as long as the agent is at something.
    private func move() {
        for line in lines { line.removeAnimation(forKey: "move") }
        guard window != nil, !isStill else { return }
        let (period, delay, lengths): (Double, Double, [Double])
        switch presence {
        case .idle: (period, delay, lengths) = (3.8, 0.25, [1, 0.78, 1])
        case .thinks: (period, delay, lengths) = (1.3, 0.15, [0.55, 1, 0.55])
        case .works: (period, delay, lengths) = (0.75, 0.15, [0.55, 1, 0.55])
        case .asks: (period, delay, lengths) = (1.8, 0.15, [0.55, 1, 0.55])
        case .listens, .done: return
        }
        let now = CACurrentMediaTime()
        for (nth, line) in lines.enumerated() {
            let move = CAKeyframeAnimation(keyPath: Self.scale)
            move.values = lengths
            move.keyTimes = [0, 0.5, 1]
            move.timingFunctions = [Self.easeInOut, Self.easeInOut]
            move.duration = period
            move.repeatCount = .infinity
            // As if it had begun before: none waits for its turn.
            move.beginTime = now - period + Double(nth) * delay
            line.add(move, forKey: "move")
        }
    }

    /// The lines come to rest, one after the other, when a turn is done.
    private func settle() {
        let now = CACurrentMediaTime()
        for (nth, line) in lines.enumerated() {
            let settle = CABasicAnimation(keyPath: Self.scale)
            settle.fromValue = 0.55
            settle.toValue = 1
            settle.duration = 0.6
            settle.timingFunction = Self.spring
            settle.beginTime = now + Double(nth) * 0.06
            settle.fillMode = .backwards
            line.add(settle, forKey: "settle")
        }
    }

    /// A key was pressed in the field: the lines reach out, and come back.
    func stir() {
        guard window != nil, !isStill else { return }
        for (line, far) in zip(lines, Self.stirs) {
            let now = line.presentation()?.value(forKeyPath: Self.scale) as? Double ?? 1
            let stir = CAKeyframeAnimation(keyPath: Self.scale)
            stir.values = [now, far, far, 1]
            stir.keyTimes = [0, 0.18, 0.32, 1]
            stir.timingFunctions = [
                CAMediaTimingFunction(name: .linear), CAMediaTimingFunction(name: .linear), Self.spring,
            ]
            stir.duration = 0.44
            line.add(stir, forKey: "stir")
        }
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

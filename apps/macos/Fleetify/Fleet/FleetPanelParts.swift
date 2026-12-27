import AppKit
import FleetifyCore
import SwiftUI

/// The small parts of Fleet's panel.
extension View {
    /// Draws a line under it, which is a point of its height.
    func underlined(_ look: Look) -> some View {
        padding(.bottom, 1).overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    /// Has it be a part of the panel, with a line under it.
    func panelPart(_ look: Look, below: CGFloat = 10) -> some View {
        frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 10)
            .padding(.bottom, below)
            .padding(.horizontal, 14)
            .underlined(look)
    }
}

/// Small letters that are all capitals.
struct PanelCapitals: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Line(text.uppercased(), 10, .bold, spacing: 0.08).foregroundStyle(look.ghost)
    }
}

/// The name of a part, and how many there are in it.
struct PanelHeading: View {
    let name: String
    let count: Int
    var icon: Glyph?

    @Environment(\.look) private var look

    init(_ name: String, _ count: Int = 0, icon: Glyph? = nil) {
        (self.name, self.count, self.icon) = (name, count, icon)
    }

    var body: some View {
        HStack(spacing: 6) {
            if let icon { Icon(icon, 10).foregroundStyle(look.ghost) }
            PanelCapitals(name)
            if count > 0 {
                Line(String(count), 10).monospacedDigit().foregroundStyle(look.dim)
            }
        }
        .padding(.top, 10)
        .padding(.bottom, 7)
        .padding(.horizontal, 14)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// The head of a part that opens and closes.
struct PanelFold: View {
    let name: String
    let icon: Glyph
    let count: Int
    let isOpen: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 0) { turn() } content: { _ in
            HStack(spacing: 8) {
                Icon(icon, 12, stroke: 2.2).foregroundStyle(FleetInk.blue)
                Line(name, 12, .semibold)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if count > 0 {
                    Line(String(count), 10).monospacedDigit().foregroundStyle(look.ghost)
                }
                Icon(isOpen ? .chevronUp : .chevronDown, 11).foregroundStyle(look.ghost)
            }
        }
    }
}

/// How a session stands, in one word.
struct PanelWord: View {
    let row: FleetPanelRow

    @Environment(\.look) private var look

    var body: some View {
        Line(row.word, 9.5, .bold, spacing: 0.06).foregroundStyle(tone).fixedSize()
    }

    private var tone: Color {
        switch row.standing {
        case .starting, .running: FleetInk.green
        case .waiting: FleetInk.amber
        case .failed: FleetInk.red
        case .idle: look.dim
        }
    }
}

// MARK: What is typed

/// A line to write in, in a box.
struct PanelField: View {
    struct Shape {
        let size: CGFloat
        let above: CGFloat
        let beside: CGFloat
        let radius: CGFloat
        /// On the panel's lighter colour.
        var isRaised = false
    }

    let name: String
    let hint: String
    let shape: Shape
    /// It has the keyboard as soon as it is there, at the end of what it holds.
    var startsFocused = false
    @Binding var text: String
    let submit: @MainActor () -> Void

    /// The caret was put where it starts.
    @State private var hasStarted = false
    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        TextField("", text: $text, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
            .textFieldStyle(.plain)
            .font(.geist(shape.size))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($isFocused)
            .onSubmit { submit() }
            .accessibilityLabel(name)
            .frame(height: shape.size * Typography.Body.leading)
            .padding(.vertical, shape.above)
            .padding(.horizontal, shape.beside)
            .onCard(radius: shape.radius, shape.isRaised ? look.srf : .white.opacity(0.04), line: look.line)
            // The room around the words is the field's too.
            .contentShape(Rectangle())
            .onTapGesture { isFocused = true }
            .onAppear { if startsFocused { isFocused = true } }
            .onChange(of: isFocused) {
                guard isFocused, startsFocused, !hasStarted else { return }
                hasStarted = true
                // AppKit selects it all first.
                Task { goToEnd() }
            }
    }

    private func goToEnd() {
        guard isFocused, let editor = NSApplication.shared.keyWindow?.firstResponder as? NSTextView else { return }
        editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
    }
}

/// "Save" and "Cancel" under what is typed.
struct PanelButtons: View {
    let size: CGFloat
    let above: CGFloat
    let beside: CGFloat
    let radius: CGFloat
    let save: @MainActor () -> Void
    let cancel: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("Save", radius: radius) { save() } content: { _ in
            Line("Save", size, .semibold)
                .foregroundStyle(rgb(0x0a0a0a))
                .padding(.vertical, above + 1)
                .padding(.horizontal, beside)
                .background(box(radius).fill(FleetInk.blue))
        }
        Press("Cancel", radius: radius) { cancel() } content: { _ in
            Line("Cancel", size)
                .foregroundStyle(look.low)
                .padding(.vertical, above)
                .padding(.horizontal, beside)
                .onCard(radius: radius, .clear, line: look.line)
        }
    }
}

// MARK: How a session stands

/// How a session stands, in a box `across` points wide (`StatusRing`).
struct PanelMark: View {
    let standing: FleetPanelStanding
    let across: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let within = max(8, (across * 0.66).rounded())
        ZStack {
            switch standing {
            case .starting: TurningRing(size: within, color: look.low)
            case .running: TurningRing(size: within, color: look.high)
            case .waiting: BreathingBars(height: (across * 0.55).rounded(), color: FleetInk.amber)
            case .failed:
                Circle()
                    .fill(FleetInk.red.opacity(Double(0x22) / 255))
                    .overlay(Circle().strokeBorder(FleetInk.red, lineWidth: 1))
                    .frame(width: within, height: within)
            case .idle:
                Circle()
                    .strokeBorder(look.theme.color.border.strong, lineWidth: 1)
                    .frame(width: within, height: within)
            }
        }
        .frame(width: across, height: across)
        .accessibilityHidden(true)
    }
}

/// A ring that fades away behind its head. Core Animation turns it.
private struct TurningRing: NSViewRepresentable {
    let size: CGFloat
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> TurningRingView { TurningRingView() }

    func updateNSView(_ view: TurningRingView, context _: Context) {
        view.show(size: size, color: NSColor(color), turns: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: TurningRingView, context _: Context) -> CGSize? {
        CGSize(width: size, height: size)
    }
}

private final class TurningRingView: NSView {
    /// How long a turn takes.
    private static let period = 1.4
    /// How many pieces it is made of, each a little stronger.
    private static let pieces = 27

    private let ring = CALayer()
    private var shown: (size: CGFloat, color: NSColor)?
    private var turns = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(ring)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(size: CGFloat, color: NSColor, turns: Bool) {
        self.turns = turns
        if shown?.size != size || shown?.color != color {
            shown = (size, color)
            draw()
        }
        turn()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        draw()
        // A layer forgets its animations when it leaves a window.
        turn()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        draw()
    }

    /// CSS's `conic-gradient`: nothing for a quarter from the top on, then more
    /// and more all the way around.
    private func draw() {
        guard let shown else { return }
        let (size, color) = shown
        let (scale, pieces) = (window?.backingScaleFactor ?? 2, Self.pieces)
        let image = NSImage(size: NSSize(width: size, height: size), flipped: true) { _ in
            let (middle, radius) = (size / 2, size / 2 - 0.375)
            for nth in 0..<pieces {
                let ends = [nth, nth + 1].map { end in
                    let angle = (90 + 270 * CGFloat(end) / CGFloat(pieces)) * .pi / 180
                    return NSPoint(x: middle + radius * sin(angle), y: middle - radius * cos(angle))
                }
                let piece = NSBezierPath()
                piece.move(to: ends[0])
                piece.line(to: ends[1])
                piece.lineWidth = 0.75
                let strength = (CGFloat(nth) + 0.5) / CGFloat(pieces)
                color.withAlphaComponent(color.alphaComponent * strength).setStroke()
                piece.stroke()
            }
            return true
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        ring.frame = CGRect(x: 0, y: 0, width: size, height: size)
        ring.contentsScale = scale
        ring.contents = image.layerContents(forContentsScale: scale)
        CATransaction.commit()
    }

    private func turn() {
        guard turns, window != nil else { return ring.removeAnimation(forKey: "turn") }
        guard ring.animation(forKey: "turn") == nil else { return }
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = 0
        turn.toValue = -2 * Double.pi
        turn.duration = Self.period
        turn.repeatCount = .infinity
        ring.add(turn, forKey: "turn")
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

/// Two bars that breathe one after the other.
private struct BreathingBars: NSViewRepresentable {
    let height: CGFloat
    let color: Color

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> BreathingBarsView { BreathingBarsView() }

    func updateNSView(_ view: BreathingBarsView, context _: Context) {
        view.show(height: height, color: NSColor(color), breathes: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: BreathingBarsView, context _: Context) -> CGSize? {
        CGSize(width: 6, height: height)
    }
}

private final class BreathingBarsView: NSView {
    private static let period = 1.8
    /// How much later the second one comes.
    private static let later = 0.25
    /// How strong and how high they are at the least.
    private static let least = (opacity: 0.4, height: 0.7)

    private let bars = [CALayer(), CALayer()]
    private var breathes = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        for bar in bars {
            bar.opacity = Float(Self.least.opacity)
            layer?.addSublayer(bar)
        }
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(height: CGFloat, color: NSColor, breathes: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (nth, bar) in bars.enumerated() {
            bar.bounds = CGRect(x: 0, y: 0, width: 2, height: height)
            bar.position = CGPoint(x: 1 + 4 * CGFloat(nth), y: height / 2)
            bar.cornerRadius = 1
            bar.backgroundColor = color.cgColor
            bar.transform = CATransform3DMakeScale(1, Self.least.height, 1)
        }
        CATransaction.commit()
        self.breathes = breathes
        breathe()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // A layer forgets its animations when it leaves a window.
        breathe()
    }

    private func breathe() {
        for (nth, bar) in bars.enumerated() {
            guard breathes, window != nil else {
                bar.removeAllAnimations()
                continue
            }
            guard bar.animation(forKey: "opacity") == nil else { continue }
            let ends = ["opacity": Self.least.opacity, "transform.scale.y": Self.least.height]
            for (path, least) in ends {
                let along = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)
                let breath = CAKeyframeAnimation(keyPath: path)
                breath.values = [least, 1, least]
                breath.keyTimes = [0, 0.5, 1]
                breath.timingFunctions = [along, along]
                breath.duration = Self.period
                breath.repeatCount = .infinity
                // As far along as it would be had it begun later.
                breath.timeOffset = nth == 0 ? 0 : Self.period - Self.later
                bar.add(breath, forKey: path)
            }
        }
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

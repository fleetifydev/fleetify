import FleetifyCore
import SwiftUI

/// The island at the top of Fleet's map (`fleet/fleet-island.tsx`): how the
/// fleet stands, and what the user should know now.
struct FleetIslandView: View {
    static let height: CGFloat = 46

    /// How wide it is in a window of this width.
    static func width(in window: CGFloat) -> CGFloat { window <= 1280 ? 460 : 560 }

    let app: AppModel
    let map: FleetMapModel
    let island: FleetIsland
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            row(island, width: island.isSteered ? width - 28 : width)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .comesIn(Motion.Easing.easeOut.animation(0.32))
                .id(island.rows)
            if island.isSteered { recenter }
        }
        .foregroundStyle(look.high)
        .frame(width: width, height: Self.height)
        .contentShape(Rectangle())
        // Its buttons take their own presses.
        .onTapGesture { map.dock.press() }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(island.whole)
        .accessibilityAction(named: Text("Open the control centre")) { map.dock.press() }
    }

    @ViewBuilder private func row(_ island: FleetIsland, width: CGFloat) -> some View {
        if let note = island.note {
            HStack(spacing: 9) {
                if note.isTrouble {
                    Icon(.triangleAlert, 13).foregroundStyle(look.theme.color.error.text)
                } else {
                    LogoMark(size: 13)
                }
                Words(note.text, 12.5)
            }
            .padding(.horizontal, 13)
        } else {
            HStack(spacing: 11) {
                rings(island)
                VStack(alignment: .leading, spacing: 2) {
                    headline(island).frame(height: (island.running == nil ? 13.5 : 12.5) * 1.2)
                    under(island).frame(height: 11.5 * 1.2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .help(island.whole)
                IslandSlot(app: app, map: map, island: island)
                    .modifier(AsWideAs(least: 196, most: 0.46 * (width - 23)))
                    .layoutPriority(1)
            }
            .padding(.leading, 9)
            .padding(.trailing, 14)
        }
    }

    private func rings(_ island: FleetIsland) -> some View {
        IslandRings(rings: island.rings)
            .overlay { IslandMark(color: look.high, breathes: island.breathes) }
            .help(island.whole)
            .overlay(alignment: .topTrailing) {
                if let unread = island.unread {
                    Press(unread.hint, radius: 8, hint: unread.hint) {
                        map.dock.keepQuiet()
                        map.toggleFeed()
                    } content: { isHovered in
                        Text(verbatim: unread.count)
                            .font(.system(size: 9, weight: .bold))
                            .monospacedDigit()
                            .foregroundStyle(.white)
                            .padding(.horizontal, 4)
                            .frame(minWidth: 15, minHeight: 15, maxHeight: 15)
                            .background(box(8).fill(IslandInk.badge(isHovered)))
                            .overlay(box(8).strokeBorder(look.theme.color.surface.sidebar, lineWidth: 1))
                    }
                    .fixedSize()
                    .keepsClosed(map.dock)
                    .offset(x: 5, y: -3)
                }
            }
    }

    // MARK: Its words

    @ViewBuilder private func headline(_ island: FleetIsland) -> some View {
        if let running = island.running {
            filter(running) { _ in Words(running.text, 12.5, spacing: -0.01) }
        } else {
            Words(island.headline, 13.5, .semibold, spacing: -0.01)
        }
    }

    @ViewBuilder private func under(_ island: FleetIsland) -> some View {
        if island.urgent.isEmpty {
            Words(island.quiet, 11.5).foregroundStyle(look.dim)
        } else {
            HStack(spacing: 5) {
                ForEach(Array(island.urgent.enumerated()), id: \.element.standing) { nth, urgent in
                    if nth > 0 { Words("·", 11.5).foregroundStyle(look.ghost) }
                    filter(urgent) { isHovered in
                        Words(urgent.text, 11.5).foregroundStyle(isHovered || urgent.isOn ? look.high : look.dim)
                    }
                }
            }
        }
    }

    /// Words that let only the sessions in a state stay.
    private func filter(
        _ filter: FleetFilter,
        @ViewBuilder words: @escaping (Bool) -> some View
    ) -> some View {
        Press(filter.text, radius: 3, hint: filter.hint) {
            map.dock.keepQuiet()
            map.filter(by: filter.standing)
        } content: { isHovered in
            words(isHovered)
        }
        .keepsClosed(map.dock)
        .accessibilityAddTraits(filter.isOn ? .isSelected : [])
    }

    private var recenter: some View {
        Press("Re-center", radius: 6, hint: "Re-center: you are steering the camera; let it follow again") {
            map.dock.keepQuiet()
            map.recenter()
        } content: { isHovered in
            Icon(.crosshair, 13)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 24, height: 22)
                .background(box(6).fill(isHovered ? look.srf2 : .clear))
        }
        .keepsClosed(map.dock)
        .padding(.trailing, 4)
    }
}

/// The colours that only the island has.
private enum IslandInk {
    static let orange = rgb(0xff9f0a)
    static let red = rgb(0xff453a)
    static let armed = rgb(0xf08a87)

    static func badge(_ isHovered: Bool) -> Color { isHovered ? rgb(0xe5605c) : rgb(0xd9534f) }

    /// How its arcs grow.
    static let along = TokenCurve(x1: 0.2, y1: 0.8, x2: 0.2, y2: 1)
}

// MARK: The rings

/// How many of the fleet's agents run, wait for the user and failed, each as its
/// part of the ring, one after the other.
private struct IslandRings: View {
    let rings: FleetRings

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Circle().stroke(look.ink(0.16), lineWidth: 2)
            arc(from: 0, rings.running, look.ink(0.88))
            arc(from: rings.running, rings.waiting, IslandInk.orange)
            arc(from: rings.running + rings.waiting, rings.failed, IslandInk.red)
        }
        .frame(width: 28, height: 28)
        .frame(width: 32, height: 32)
        .accessibilityHidden(true)
    }

    /// One that wasn't there comes at once.
    @ViewBuilder private func arc(from: Double, _ long: Double, _ color: Color) -> some View {
        if long > 0 {
            Circle()
                .trim(from: from, to: min(from + long, 1))
                .stroke(color, lineWidth: 2)
                .rotationEffect(.degrees(-90))
                .moves(IslandInk.along.animation(0.6), with: [from, long])
        }
    }
}

/// Fleetify's three lines in the middle of the rings. They breathe while agents
/// work: Core Animation sees to it, so the app has nothing to do for it.
private struct IslandMark: NSViewRepresentable {
    let color: Color
    let breathes: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> IslandMarkView { IslandMarkView() }

    func updateNSView(_ view: IslandMarkView, context _: Context) {
        view.show(color: NSColor(color), breathes: breathes && !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: IslandMarkView, context _: Context) -> CGSize? {
        CGSize(width: 32, height: 32)
    }
}

private final class IslandMarkView: NSView {
    /// Each line's width, how far down it is, and how strong. The shape is heavy
    /// on its left, so it stands a little to the right.
    private static let lines: [(width: CGFloat, y: CGFloat, strength: Float)] = [
        (10.6, 11.5, 1), (7.4, 14.9, 0.85), (4.7, 18.3, 0.7),
    ]

    private let whole = CALayer()
    private let lines = lines.map { _ in CALayer() }
    private var breathes = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        for (line, shape) in zip(lines, Self.lines) {
            line.frame = CGRect(x: 11.4, y: 32 - shape.y - 2.2, width: shape.width, height: 2.2)
            line.cornerRadius = 1.1
            line.opacity = shape.strength
            whole.addSublayer(line)
        }
        layer?.addSublayer(whole)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(color: NSColor, breathes: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for line in lines { line.backgroundColor = color.cgColor }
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
        guard breathes, window != nil else { return whole.removeAnimation(forKey: "breath") }
        guard whole.animation(forKey: "breath") == nil else { return }
        let along = CAMediaTimingFunction(controlPoints: 0.42, 0, 0.58, 1)
        let breath = CAKeyframeAnimation(keyPath: "opacity")
        breath.values = [1, 0.6, 1]
        breath.keyTimes = [0, 0.5, 1]
        breath.timingFunctions = [along, along]
        breath.duration = 3.4
        breath.repeatCount = .infinity
        whole.add(breath, forKey: "breath")
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

// MARK: What to know now

/// The fact that has its turn. While the pointer is on it, what can be done at
/// once takes its place.
private struct IslandSlot: View {
    /// The curve of one fact's coming and the other's going.
    private static let crossing = TokenCurve(x1: 0.4, y1: 0, x2: 0.2, y2: 1)

    let app: AppModel
    let map: FleetMapModel
    let island: FleetIsland

    @State private var isHovered = false
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let swap = Motion.Easing.ease.animation(0.16)
        ZStack(alignment: .trailing) {
            if let fact = island.fact {
                FactView(fact: fact, letters: island.letters, rolls: island.rolls)
                    .comesIn(Self.crossing.animation(0.55))
                    .id(fact.key)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
        // What goes makes no room for itself.
        .overlay(alignment: .trailing) {
            if let fact = island.outgoing, !reduceMotion {
                FactView(fact: fact, letters: [FleetLetter(text: fact.value, rolls: false)], rolls: 0)
                    .modifier(GoesOut(animation: Self.crossing.animation(0.45)))
                    .id(fact.key)
                    .accessibilityHidden(true)
            }
        }
        .fadesAlone(swap, isShown: !isHovered)
        .overlay(alignment: .trailing) {
            quick
                .fixedSize()
                .offset(x: 4)
                .fadesAlone(swap, isShown: isHovered)
                .allowsHitTesting(isHovered)
                .disabled(!isHovered)
                .accessibilityHidden(!isHovered)
        }
        .contentShape(Rectangle())
        .onHover { isOn in
            isHovered = isOn
            if !isOn, island.stop?.asks != nil { map.leftStopAll() }
        }
    }

    // MARK: What can be done at once

    private var quick: some View {
        HStack(spacing: 2) {
            button("New agent", { app.newSession() }) { Icon(.plus, 14) }
            if let stop = island.stop {
                button(stop.hint, asks: stop.asks, { map.pressStopAll() }) { FilledSquare() }
            }
            button("Activity", { map.toggleFeed() }) { Icon(.activity, 14) }
            button(island.finds, { map.dock.search() }) { Icon(.search, 14) }
        }
    }

    private func button(
        _ hint: String,
        asks: String? = nil,
        _ action: @escaping @MainActor () -> Void,
        @ViewBuilder icon: @escaping () -> some View
    ) -> some View {
        Press(hint, radius: 7, hint: hint) {
            map.dock.keepQuiet()
            action()
        } content: { isHovered in
            HStack(spacing: 6) {
                icon()
                if let asks { Words(asks, 12.5) }
            }
            .foregroundStyle(asks != nil ? IslandInk.armed : isHovered ? look.high : look.dim)
            .padding(.horizontal, 7)
            .frame(minWidth: 28, minHeight: 28, maxHeight: 28)
            .background(box(7).fill(ground(isHovered, isArmed: asks != nil)))
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .keepsClosed(map.dock)
    }

    private func ground(_ isHovered: Bool, isArmed: Bool) -> Color {
        isArmed ? IslandInk.badge(false).opacity(0.18) : isHovered ? look.srf2 : look.srf2.opacity(0)
    }
}

/// Lucide's square, filled, in the colour of the text around it.
private struct FilledSquare: View {
    var body: some View {
        let unit: CGFloat = 11 / 24
        // Its line lies on its edge.
        RoundedRectangle(cornerRadius: 3 * unit, style: .circular)
            .frame(width: 20 * unit, height: 20 * unit)
            .frame(width: 11, height: 11)
    }
}

/// Fades away as it appears.
private struct GoesOut: ViewModifier {
    let animation: Animation

    @State private var isGone = false

    func body(content: Content) -> some View {
        content
            .opacity(isGone ? 0 : 1)
            .onAppear {
                withAnimation(animation) { isGone = true }
            }
    }
}

/// A fact in two short lines, with its mark.
private struct FactView: View {
    private static let size: CGFloat = 10.5
    private static let line = 1.15 * size

    let fact: FleetFact
    let letters: [FleetLetter]
    let rolls: UInt32

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            VStack(alignment: .trailing, spacing: 0) {
                HStack(spacing: 0) {
                    ForEach(Array(letters.enumerated()), id: \.offset) { _, letter in
                        if letter.rolls {
                            self.letter(letter)
                                .comesIn(
                                    IslandInk.along.animation(0.42), from: CGSize(width: 0, height: 0.7 * Self.line)
                                )
                                .id(rolls)
                        } else {
                            self.letter(letter)
                        }
                    }
                }
                .fixedSize()
                .frame(height: Self.line)
                .clipped()
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(fact.value)
                Words(fact.label, Self.size)
                    .modifier(AsWideAs(most: 210))
                    .frame(height: Self.line)
            }
            .foregroundStyle(fact.isUrgent ? look.med : look.dim)
            FactMark(mark: fact.mark)
        }
    }

    private func letter(_ letter: FleetLetter) -> some View {
        Words(letter.text, Self.size, .semibold, spacing: -0.015).monospacedDigit()
    }
}

/// The mark beside a fact: a share fills its circle, a time is a small clock.
private struct FactMark: View {
    let mark: FleetFactMark

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Circle().stroke(look.ink(isFace ? 0.5 : 0.16), lineWidth: 1.6)
            within
        }
        .frame(width: 13, height: 13)
        .frame(width: 18, height: 18)
        .accessibilityHidden(true)
    }

    private var isFace: Bool {
        switch mark {
        case .share, .retry: false
        case .wait, .run, .done: true
        }
    }

    @ViewBuilder private var within: some View {
        switch mark {
        case .share(let part, let level):
            Circle()
                .trim(from: 0, to: min(part, 1))
                .stroke(color(of: level), style: StrokeStyle(lineWidth: 1.6, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .moves(IslandInk.along.animation(0.6), with: part)
        case .retry: RetryArc()
        case .wait: lines([[(0, 0), (0, -3.8)], [(0, 0), (2.6, 1.6)]], 1.5)
        case .run: lines([[(0, 0), (0, -4)], [(0, 0), (-2.4, -1.8)]], 1.6)
        case .done: lines([[(-2.8, 0.2), (-0.8, 2.2), (3, -2)]], 1.6)
        }
    }

    private func color(of level: FleetLevel) -> Color {
        switch level {
        case .enough: look.ink(0.85)
        case .low: IslandInk.orange
        case .out: IslandInk.red
        }
    }

    /// Lines through points around the mark's middle.
    private func lines(_ lines: [[(x: CGFloat, y: CGFloat)]], _ width: CGFloat) -> some View {
        Path { path in
            for line in lines {
                for (nth, point) in line.enumerated() {
                    let place = CGPoint(x: 6.5 + point.x, y: 6.5 + point.y)
                    if nth == 0 { path.move(to: place) } else { path.addLine(to: place) }
                }
            }
        }
        .stroke(look.high, style: StrokeStyle(lineWidth: width, lineCap: .round, lineJoin: .round))
    }
}

/// The arc of an agent that tries again.
private struct RetryArc: NSViewRepresentable {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> SpinnerView { SpinnerView(part: 0.3, ring: 0, period: 1.6) }

    func updateNSView(_ view: SpinnerView, context _: Context) {
        view.show(size: 18, stroke: 1.6, inset: 2.5, color: NSColor(IslandInk.orange), turns: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: SpinnerView, context _: Context) -> CGSize? {
        CGSize(width: 18, height: 18)
    }
}

import AppKit
import FleetifyCore
import SwiftUI

// What the bodies of the map's open cards are made of (`fleet/card-body.tsx`).
// Their sizes are px of the map: `cardScale` says how large one is drawn.

private struct CardScaleKey: EnvironmentKey {
    static let defaultValue: CGFloat = 1
}

extension EnvironmentValues {
    /// How large a px of the map is drawn in the card that this is in.
    var cardScale: CGFloat {
        get { self[CardScaleKey.self] }
        set { self[CardScaleKey.self] = newValue }
    }

    /// CSS's line of 1 px in a card, which never gets thinner than the display
    /// can show.
    var cardLine: CGFloat { max(cardScale, 1 / displayScale) }
}

// MARK: Text

/// The font that a card's text is in.
enum CardFont {
    case geist, code

    func font(_ size: CGFloat, _ weight: Font.Weight) -> Font {
        self == .code ? .code(size, weight) : .geist(size, weight)
    }

    /// How high its own lines are, in parts of its size.
    @MainActor var natural: CGFloat { self == .code ? Self.codeLine : 1.3 }

    @MainActor private static let codeLine: CGFloat = {
        let font = NSFont.monospacedSystemFont(ofSize: 100, weight: .regular)
        return (font.ascender - font.descender) / 100
    }()
}

/// A line of a card's text, `height` high. What is too long ends in "…".
struct CardLine: View {
    let text: String
    let size: CGFloat
    let height: CGFloat
    var weight = Font.Weight.regular
    var font = CardFont.geist
    /// CSS's `letter-spacing`, in em.
    var spacing: CGFloat = 0

    @Environment(\.cardScale) private var scale

    init(
        _ text: String,
        _ size: CGFloat,
        _ height: CGFloat,
        _ weight: Font.Weight = .regular,
        font: CardFont = .geist,
        spacing: CGFloat = 0
    ) {
        self.text = text
        self.size = size
        self.height = height
        self.weight = weight
        self.font = font
        self.spacing = spacing
    }

    var body: some View {
        Text(verbatim: text)
            .font(font.font(size * scale, weight).monospacedDigit())
            .tracking(spacing * size * scale)
            .lineLimit(1)
            .truncationMode(.tail)
            .frame(height: height * scale)
    }
}

/// A card's text on as many lines as it takes, or as `lineLimit` lets it.
struct CardText: View {
    let text: String
    let size: CGFloat
    let height: CGFloat
    var weight = Font.Weight.regular
    var font = CardFont.geist
    var spacing: CGFloat = 0

    @Environment(\.cardScale) private var scale

    init(
        _ text: String,
        _ size: CGFloat,
        _ height: CGFloat,
        _ weight: Font.Weight = .regular,
        font: CardFont = .geist,
        spacing: CGFloat = 0
    ) {
        self.text = text
        self.size = size
        self.height = height
        self.weight = weight
        self.font = font
        self.spacing = spacing
    }

    var body: some View {
        // CSS has half of what a line is higher above it, and half below.
        let more = max(0, height - font.natural * size) * scale
        Text(verbatim: text)
            .font(font.font(size * scale, weight))
            .tracking(spacing * size * scale)
            .lineSpacing(more)
            .truncationMode(.tail)
            .padding(.vertical, more / 2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: Boxes

extension View {
    /// Puts this in a box of a card with a line around it, which takes room at
    /// each side as CSS's `border` does.
    func boxed(_ radius: CGFloat, _ fill: Color, line: Color) -> some View {
        modifier(Boxed(radius: radius, fill: fill, line: line))
    }

    /// Room around this, px of the map.
    func room(_ edges: Edge.Set = .all, _ length: CGFloat) -> some View {
        modifier(Room(edges: edges, length: length))
    }
}

private struct Boxed: ViewModifier {
    let radius: CGFloat
    let fill: Color
    let line: Color

    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var width

    func body(content: Content) -> some View {
        let shape = box(radius * scale)
        content
            .padding(width)
            .background(shape.fill(fill).allowsHitTesting(false))
            .clipShape(shape)
            .overlay(shape.strokeBorder(line, lineWidth: width).allowsHitTesting(false))
    }
}

private struct Room: ViewModifier {
    let edges: Edge.Set
    let length: CGFloat

    @Environment(\.cardScale) private var scale

    func body(content: Content) -> some View { content.padding(edges, length * scale) }
}

/// Below each other, `gap` px of the map apart.
struct CardColumn<Content: View>: View {
    let gap: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.cardScale) private var scale

    init(_ gap: CGFloat, @ViewBuilder content: () -> Content) {
        self.gap = gap
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: gap * scale) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Beside each other, `gap` px of the map apart.
struct CardRow<Content: View>: View {
    let gap: CGFloat
    let alignment: VerticalAlignment
    @ViewBuilder let content: Content

    @Environment(\.cardScale) private var scale

    init(_ gap: CGFloat, _ alignment: VerticalAlignment = .center, @ViewBuilder content: () -> Content) {
        self.gap = gap
        self.alignment = alignment
        self.content = content()
    }

    var body: some View { HStack(alignment: alignment, spacing: gap * scale) { content } }
}

/// Text that scrolls once it is higher than `most`. The map hears of a press on
/// it, and of the wheel where there is nothing to scroll.
struct CardScroll<Content: View>: View {
    let most: CGFloat
    let map: FleetMapModel
    @ViewBuilder let content: Content

    @Environment(\.cardScale) private var scale

    var body: some View {
        AtMost(height: most * scale) {
            content
                .allowsHitTesting(false)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(FleetGround(map: map))
        }
    }
}

/// Lies behind what scrolls in a card, where the map's own view doesn't hear the
/// pointer.
private struct FleetGround: NSViewRepresentable {
    let map: FleetMapModel

    func makeNSView(context _: Context) -> FleetGroundView { FleetGroundView(map: map) }

    func updateNSView(_: FleetGroundView, context _: Context) {}
}

/// Leaves what the pointer does to the map's view.
final class FleetGroundView: NSView {
    private let map: FleetMapModel

    init(map: FleetMapModel) {
        self.map = map
        super.init(frame: .zero)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    override func mouseDown(with event: NSEvent) { map.surface?.mouseDown(with: event) }

    override func mouseDragged(with event: NSEvent) { map.surface?.mouseDragged(with: event) }

    override func mouseUp(with event: NSEvent) { map.surface?.mouseUp(with: event) }

    override func otherMouseDown(with event: NSEvent) { map.surface?.otherMouseDown(with: event) }

    override func otherMouseDragged(with event: NSEvent) { map.surface?.otherMouseDragged(with: event) }

    override func otherMouseUp(with event: NSEvent) { map.surface?.otherMouseUp(with: event) }
}

/// A box for a command or for what went wrong.
struct CardInset: View {
    let text: String
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        CardScroll(most: 168, map: map) {
            CardText(text, 11.5, 17.825, font: .code)
                .foregroundStyle(look.high)
                .room(.vertical, 8)
                .room(.horizontal, 11)
        }
        // `color-mix(in srgb, var(--bg) 70%, #000)`
        .background(.black.opacity(0.3))
        .boxed(7, look.theme.color.surface.page, line: look.theme.color.border.strong)
    }
}

// MARK: Titles

/// What the user is needed for, or what broke.
struct CardKicker: View {
    let title: String
    let about: String?
    let color: Color

    @Environment(\.look) private var look

    var body: some View {
        CardRow(7) {
            words(title, .semibold).foregroundStyle(color).fixedSize()
            if let about {
                words("·").foregroundStyle(look.ghost).fixedSize()
                words(about, .medium).foregroundStyle(look.med)
            }
        }
        .allowsHitTesting(false)
    }

    private func words(_ text: String, _ weight: Font.Weight = .regular) -> CardLine {
        CardLine(text.uppercased(), 10, 11, weight, font: .code, spacing: 0.12)
    }
}

/// A titled part of the body.
struct CardGroup<End: View, Content: View>: View {
    let title: String
    let count: UInt32?
    let end: End
    let content: Content

    @Environment(\.look) private var look

    init(
        _ title: String,
        count: UInt32? = nil,
        @ViewBuilder end: () -> End,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.count = count
        self.end = end()
        self.content = content()
    }

    var body: some View {
        CardColumn(1) {
            CardRow(6) {
                CardLine(title.uppercased(), 10.5, 15.75, .medium, spacing: 0.5 / 10.5)
                    .foregroundStyle(look.ghost)
                    .allowsHitTesting(false)
                if let count {
                    CardLine("\(count)", 11, 16.5, .medium)
                        .foregroundStyle(look.ghost)
                        .allowsHitTesting(false)
                }
                Spacer(minLength: 0).allowsHitTesting(false)
                end
            }
            .room(.top, 2)
            .room(.horizontal, 3)
            .room(.bottom, 4)
            content
        }
    }
}

extension CardGroup where End == EmptyView {
    init(_ title: String, count: UInt32? = nil, @ViewBuilder content: () -> Content) {
        self.init(title, count: count, end: { EmptyView() }, content: content)
    }
}

/// How many are left out.
struct CardMore: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        CardLine(text, 10.5, 15.75).foregroundStyle(look.ghost).room(.top, 2).allowsHitTesting(false)
    }
}

// MARK: What is pressed

/// Whether what is pressed right now is the second of a double click. A button
/// that another one takes the place of leaves that alone: it would be the
/// other's.
@MainActor var isPressedAgain: Bool {
    guard let event = NSApplication.shared.currentEvent, event.type == .leftMouseUp else { return false }
    return event.clickCount > 1
}

/// Words to press.
struct CardLink: View {
    let name: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.action = action
    }

    var body: some View {
        Press(name, radius: 3, action: action) { isHovered in
            CardLine(name, 10.5, 15.75, .medium)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .fixedSize()
        }
    }
}

/// A button that answers a question (`.fr-btn`).
struct CardAnswer: View {
    let name: String
    let isPrimary: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    init(_ name: String, isPrimary: Bool = false, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.isPrimary = isPrimary
        self.action = action
    }

    var body: some View {
        Press(name, radius: 14 * scale) {
            if !isPressedAgain { action() }
        } content: { isHovered in
            Text(verbatim: name)
                .font(.system(size: 12 * scale, weight: isPrimary ? .semibold : .medium))
                .tracking(-0.12 * scale)
                .foregroundStyle(isPrimary ? look.pick(dark: rgb(0x0b0b0c), light: .white) : look.high)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 11 * scale)
                .frame(height: 28 * scale)
                .background { if isPrimary { solid(isHovered) } else { faint(isHovered) } }
        }
    }

    private func faint(_ isHovered: Bool) -> some View {
        Capsule()
            .fill(look.ink(isHovered ? 0.1 : 0.06))
            .overlay(Capsule().strokeBorder(look.ink(0.1), lineWidth: line))
    }

    private func solid(_ isHovered: Bool) -> some View {
        let colors: [UInt32] = look.pick(dark: [0xffffff, 0xebebef], light: [0x2c2c2e, 0x1c1c1e])
        let under = TokenShadow(.black.opacity(look.pick(dark: 0.35, light: 0.25)), y: scale, blur: 2 * scale)
        let top = TokenShadow(.white.opacity(look.pick(dark: 0.9, light: 0.14)), y: scale, inset: true)
        let bottom = TokenShadow(.black.opacity(0.07), y: -scale, inset: true)
        return Capsule()
            .fill(LinearGradient(colors: colors.map { rgb($0) }, startPoint: .top, endPoint: .bottom))
            // `filter: brightness(1.05)`
            .brightness(isHovered ? 0.05 * look.pick(dark: 1, light: 0.15) : 0)
            .shadows(look.pick(dark: [top, bottom, under], light: [top, under]), radius: 14 * scale)
    }
}

// MARK: Marks

/// How a step of the plan or a sub-agent stands.
struct CardMark: View {
    enum Kind {
        case idle, work, done, failed
    }

    let kind: Kind
    let size: CGFloat
    /// How strong the ring is around the sign.
    let ring: Double

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        if kind == .work {
            Spinner(size: size * scale, stroke: 1.7, color: look.med)
        } else {
            let unit = size * scale / 16
            let pen = StrokeStyle(lineWidth: 1.7 * unit, lineCap: .round, lineJoin: .round)
            ZStack {
                Circle().stroke(style: pen).frame(width: 13.3 * unit, height: 13.3 * unit).opacity(ring)
                sign(unit).stroke(style: pen)
            }
            .foregroundStyle(kind == .failed ? FleetInk.red : look.dim)
            .frame(width: size * scale, height: size * scale)
        }
    }

    private func sign(_ unit: CGFloat) -> Path {
        let at = { (x: CGFloat, y: CGFloat) in CGPoint(x: x * unit, y: y * unit) }
        return Path { path in
            switch kind {
            case .done:
                path.move(to: at(5.1, 8.35))
                path.addLine(to: at(7.1, 10.35))
                path.addLine(to: at(10.9, 6.15))
            case .failed:
                path.move(to: at(5.75, 5.75))
                path.addLine(to: at(10.25, 10.25))
                path.move(to: at(10.25, 5.75))
                path.addLine(to: at(5.75, 10.25))
            case .idle, .work: break
            }
        }
    }
}

/// The mark of a step that runs: a ring whose top side is stronger, and turns.
struct CardRunning: NSViewRepresentable {
    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> SpinnerView { SpinnerView(part: 0.25, ring: 0.18 / 0.7, period: 0.8) }

    func updateNSView(_ view: SpinnerView, context _: Context) {
        let color = NSColor(look.high.opacity(0.7))
        view.show(size: 10 * scale, stroke: scale, color: color, turns: !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: SpinnerView, context _: Context) -> CGSize? {
        CGSize(width: 10 * scale, height: 10 * scale)
    }
}

/// The dot of a turn. It breathes while the agent is at it.
struct CardNode: NSViewRepresentable {
    let color: Color
    let breathes: Bool

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeNSView(context _: Context) -> CardNodeView { CardNodeView() }

    func updateNSView(_ view: CardNodeView, context _: Context) {
        let ground = NSColor(look.theme.color.surface.page)
        view.show(size: 9 * scale, line: line, NSColor(color), on: ground, breathes: breathes && !reduceMotion)
    }

    func sizeThatFits(_: ProposedViewSize, nsView _: CardNodeView, context _: Context) -> CGSize? {
        CGSize(width: 9 * scale, height: 9 * scale)
    }
}

final class CardNodeView: NSView {
    private let dot = CAShapeLayer()
    private var breathes = false

    init() {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.addSublayer(dot)
    }

    @available(*, unavailable)
    required init?(coder _: NSCoder) { fatalError("made in code only") }

    func show(size: CGFloat, line: CGFloat, _ color: NSColor, on ground: NSColor, breathes: Bool) {
        let around = CGRect(x: 0, y: 0, width: size, height: size)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        dot.bounds = around
        dot.position = CGPoint(x: size / 2, y: size / 2)
        dot.path = CGPath(ellipseIn: around.insetBy(dx: line / 2, dy: line / 2), transform: nil)
        dot.lineWidth = line
        dot.strokeColor = color.cgColor
        dot.fillColor = ground.cgColor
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
        guard breathes, window != nil else { return dot.removeAnimation(forKey: "breathe") }
        guard dot.animation(forKey: "breathe") == nil else { return }
        let curve = Motion.Easing.easeInOut
        let points = [curve.x1, curve.y1, curve.x2, curve.y2].map { Float($0) }
        let ease = CAMediaTimingFunction(controlPoints: points[0], points[1], points[2], points[3])
        let breathe = CAKeyframeAnimation(keyPath: "opacity")
        breathe.values = [1, 0.35, 1]
        breathe.keyTimes = [0, 0.5, 1]
        breathe.timingFunctions = [ease, ease]
        breathe.duration = 1.6
        breathe.repeatCount = .infinity
        dot.add(breathe, forKey: "breathe")
    }

    override func hitTest(_: NSPoint) -> NSView? { nil }
}

/// The lines that came and went.
struct CardChanges: View {
    let lines: FleetLines
    let size: CGFloat
    let height: CGFloat
    var weight = Font.Weight.regular
    var font = CardFont.code

    var body: some View {
        HStack(spacing: 0) {
            CardLine(lines.added + " ", size, height, weight, font: font).foregroundStyle(FleetInk.green)
            CardLine(lines.removed, size, height, weight, font: font).foregroundStyle(FleetInk.red)
        }
        .fixedSize()
    }
}

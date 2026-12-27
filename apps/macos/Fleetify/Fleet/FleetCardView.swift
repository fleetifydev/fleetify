import FleetifyCore
import SwiftUI

/// A session's card on the map (`fleet/fleet-cards.tsx`). What an open one has
/// under its face lies over it (`FleetBodies`).
struct FleetCardView: View, Equatable {
    private static let radius: CGFloat = 14
    /// The space that the places of its parts are in.
    nonisolated fileprivate static let space = "fleet card"

    let card: FleetCardSpot
    let face: FleetCard
    /// How large its text is on the map.
    let text: CGFloat
    let map: FleetMapModel

    @Environment(\.look) private var look
    @Environment(\.displayScale) private var pixels

    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.card == other.card && one.face == other.face && one.text == other.text
    }

    /// Which line is around it.
    private enum Edge {
        case plain, hovered, urgent, selected
    }

    private var edge: Edge {
        let isUrgent = FleetInk.urgent(face.standing) != nil
        if card.isSelected, isUrgent || !card.isHovered { return .selected }
        if isUrgent { return .urgent }
        return card.isHovered ? .hovered : .plain
    }

    var body: some View {
        let scale = card.spot.scale
        let radius = Self.radius * scale
        let fade = Motion.Easing.ease.animation(0.28)
        let urgent = FleetInk.urgent(face.standing)
        let height = card.open?.face ?? card.spot.h
        FaceView(face: face, scale: scale, e: (card.open?.text ?? text) * scale, map: map)
            .frame(width: card.spot.w, height: height, alignment: .topLeading)
            .coordinateSpace(.named(Self.space))
            // Under the pointer, another surface lies over the line too.
            .background { if card.isFaceHovered { wash } }
            .frame(width: card.spot.w, height: card.spot.h, alignment: .topLeading)
            .background {
                // The colours fade into each other, but nothing else: the card
                // may be moving meanwhile.
                ZStack {
                    let isRaised = card.isSelected && urgent != nil
                    box(radius).fill(look.theme.color.fleet.card)
                    // One that waits or failed gets another surface while it is
                    // selected.
                    box(radius).fill(look.theme.color.surface.sidebar).fadesAlone(fade, isShown: isRaised)
                    if card.isPicked {
                        line(look.high, 1.5)
                    } else {
                        line(look.theme.color.fleet.cardLine).fadesAlone(fade, isShown: edge == .plain)
                        line(look.ink(0.13)).fadesAlone(fade, isShown: edge == .hovered)
                        line((urgent ?? .clear).opacity(0.3)).fadesAlone(fade, isShown: edge == .urgent)
                        line(look.ink(0.2)).fadesAlone(fade, isShown: edge == .selected)
                    }
                }
            }
            .background { if let ring = card.ring { light(ring) } }
            .shadows(depth, radius: radius)
            .overlay(alignment: .topLeading) { if let number = card.number { badge(number) } }
            .at(card.spot, pixels)
            .allowsHitTesting(false)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(says)
            .accessibilityValue(card.open?.isOpen == true ? "Open" : "Closed")
            .accessibilityAddTraits(card.isSelected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { map.press(.card(sessionId: card.id)) }
            .accessibilityAction(named: Text(card.open?.isOpen == true ? "Close card" : "Open card")) {
                map.toggle(card.id)
            }
    }

    /// What lies over the face under the pointer. An open card goes on below it.
    private var wash: some View {
        let isOpen = card.open?.isOpen == true
        let round = (isOpen ? 12 : Self.radius) * card.spot.scale
        return UnevenRoundedRectangle(
            topLeadingRadius: round,
            bottomLeadingRadius: isOpen ? 0 : round,
            bottomTrailingRadius: isOpen ? 0 : round,
            topTrailingRadius: round,
            style: .circular
        )
        .fill(look.srf)
    }

    private var says: String {
        let standing =
            switch face.standing {
            case .needs: "needs you"
            case .failed: "failed"
            case .working: "working"
            case .done: "done"
            }
        return [face.title, standing, face.doing, face.time].compactMap(\.self).joined(separator: ", ")
    }

    /// A line around it, inside of it. One thinner than a pixel of the display is
    /// as much fainter.
    private func line(_ color: Color, _ width: CGFloat = 1) -> some View {
        let (width, least) = (width * card.spot.scale, 1 / pixels)
        return box(Self.radius * card.spot.scale)
            .strokeBorder(color, lineWidth: max(width, least))
            .opacity(min(width / least, 1))
    }

    /// `shadow.fleetCard`, as large as the card is drawn.
    private var depth: [TokenShadow] {
        let scale = card.spot.scale
        return look.theme.shadow.fleetCard.map {
            TokenShadow($0.color, y: $0.y * scale, blur: $0.blur * scale, spread: $0.spread * scale)
        }
    }

    /// The light around a card whose state just changed.
    private func light(_ ring: FleetRing) -> some View {
        let color =
            switch ring.standing {
            case .needs: FleetInk.amber
            case .failed: FleetInk.red
            case .working: rgb(0xebebf0, 0.7)
            case .done: rgb(0xa0a0a0, 0.6)
            }
        let width = ring.width * card.spot.scale
        return box(Self.radius * card.spot.scale + width)
            .strokeBorder(color, lineWidth: width)
            .opacity(ring.strength)
            .padding(-width)
    }

    /// The number that jumps to it.
    private func badge(_ number: UInt32) -> some View {
        let scale = card.spot.scale
        let waits = FleetInk.urgent(face.standing) != nil
        return Text(verbatim: "\(number)")
            .font(.code(9.5 * scale, .semibold))
            .foregroundStyle(waits ? FleetInk.amber : look.dim)
            .frame(width: 15 * scale, height: 15 * scale)
            .background {
                box(4 * scale)
                    .fill(look.theme.color.surface.page)
                    .overlay {
                        let line = waits ? FleetInk.amber.opacity(0.55) : look.theme.color.border.strong
                        box(4 * scale).strokeBorder(line, lineWidth: 1)
                    }
            }
            .offset(x: -7 * scale, y: -7 * scale)
    }
}

// MARK: The face

/// What a card says of its session (`fleet/card-face.tsx`). Its text keeps its
/// size on screen while the camera moves, and as much is shown as then fits.
private struct FaceView: View {
    let face: FleetCard
    let scale: CGFloat
    /// The size of its text, which the sizes of its parts are parts of.
    let e: CGFloat
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 0.6 * e) {
            state.padding(.top, 0.075 * e)
            VStack(alignment: .leading, spacing: 0) {
                top
                if let doing = face.doing, face.lines > 0 { line(doing) }
                if !face.rows.isEmpty || !face.steps.isEmpty || !face.files.isEmpty {
                    // What is left of the height goes above this and the foot.
                    Spacer(minLength: 0)
                    details
                }
                Spacer(minLength: 0)
                foot
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 13 * scale + 0.2 * e)
        .padding(.vertical, 12 * scale)
    }

    @ViewBuilder private var state: some View {
        let size = 1.15 * e
        switch face.standing {
        case .working: Loader(size: size, stroke: 2, color: look.low)
        case .needs: Icon(.circleHelp, size).foregroundStyle(FleetInk.amber)
        case .failed: Icon(.circleX, size).foregroundStyle(FleetInk.red)
        case .done: Icon(.circleCheckBig, size).foregroundStyle(look.dim)
        }
    }

    private var top: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0.7 * e) {
            FaceText(face.title, e, .semibold, spacing: -0.01)
                .foregroundStyle(face.standing == .done ? look.med : look.high)
                .frame(height: 1.3 * e)
                .frame(maxWidth: .infinity, alignment: .leading)
            FaceText(face.time, 0.78 * e, em: e, isTabular: true)
                .foregroundStyle(look.ghost)
                .fixedSize()
        }
        .frame(height: 1.3 * e, alignment: .top)
    }

    private func line(_ doing: String) -> some View {
        let size = 0.86 * e
        // CSS has half of what a line is higher above it, and half below.
        let more = (1.3 - FaceText.natural) * size
        return Text(verbatim: doing)
            .font(.system(size: size))
            .tracking(FaceText.spacing * e)
            .lineSpacing(more)
            .lineLimit(Int(face.lines))
            .truncationMode(.tail)
            .foregroundStyle(look.med)
            .padding(.vertical, more / 2)
            .holds(.doing, of: face.id, on: map)
            .padding(.top, 0.12 * e)
    }

    @ViewBuilder private var details: some View {
        let size = 0.8 * e
        VStack(alignment: .leading, spacing: 0) {
            FaceRows(rows: face.rows, size: size)
            if !face.steps.isEmpty || !face.files.isEmpty {
                HStack(alignment: .top, spacing: 1.1 * size) {
                    FaceRows(rows: face.steps, size: size)
                    FaceRows(rows: face.files, size: size)
                        .padding(.leading, 1.1 * size + 1)
                        .overlay(alignment: .leading) {
                            Rectangle().fill(look.theme.color.border.strong).frame(width: 1)
                        }
                }
            }
        }
        .padding(.top, 0.25 * e)
    }

    private var foot: some View {
        let size = 0.78 * e
        return HStack(spacing: 0.7 * e) {
            ForEach(Array(face.servers.enumerated()), id: \.offset) { index, server in
                HStack(spacing: 0.3 * size) {
                    Circle().fill(color(of: server.tone)).frame(width: 0.5 * size, height: 0.5 * size)
                    FaceText(server.name, size, em: e).foregroundStyle(look.dim)
                }
                .modifier(AsWideAs(most: 10 * size))
                .holds(.server(index), of: face.id, on: map)
                .layoutPriority(1)
            }
            FaceText(face.facts, size, em: e)
                .foregroundStyle(look.ghost)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let changed = face.changed {
                FaceLines(lines: changed.lines, size: size, em: e)
                    .holds(.changed, of: face.id, on: map)
                    .layoutPriority(2)
            }
        }
        .frame(height: 1.35 * size)
        .padding(.top, 0.3 * e)
    }

    private func color(of tone: ProviderTone) -> Color {
        switch tone {
        case .good: providerGreen
        case .pending: providerAmber
        case .bad: FleetInk.red
        case .idle: look.ghost
        }
    }
}

extension View {
    /// Has the map say something of its own where this part of a card is.
    fileprivate func holds(_ part: FleetTips.Part, of session: String, on map: FleetMapModel) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(FleetCardView.space)) } action: {
            map.hold(part, of: session, at: $0)
        }
    }
}

/// A line of a card's text, in the system's font. Its letters are as far apart
/// as those of the whole card, whose text is `em` large.
struct FaceText: View {
    static let spacing: CGFloat = -0.006
    /// How high a line of the system's font is by itself, in parts of its size.
    static let natural: CGFloat = {
        let font = NSFont.systemFont(ofSize: 100)
        return (font.ascender - font.descender) / 100
    }()

    let text: String
    let size: CGFloat
    let weight: Font.Weight
    let tracking: CGFloat
    /// Its digits are all as wide.
    let isTabular: Bool

    init(
        _ text: String,
        _ size: CGFloat,
        _ weight: Font.Weight = .regular,
        em: CGFloat? = nil,
        spacing: CGFloat = spacing,
        isTabular: Bool = false
    ) {
        self.text = text
        self.size = size
        self.weight = weight
        tracking = spacing * (em ?? size)
        self.isTabular = isTabular
    }

    private var font: Font { .system(size: size, weight: weight) }

    var body: some View {
        Text(verbatim: text)
            .font(isTabular ? font.monospacedDigit() : font)
            .tracking(tracking)
            .lineLimit(1)
            .truncationMode(.tail)
    }
}

/// The lines that were written and removed.
struct FaceLines: View {
    let lines: FleetLines
    let size: CGFloat
    let em: CGFloat

    var body: some View {
        HStack(spacing: 0.45 * size) {
            FaceText(lines.added, size, .medium, em: em, isTabular: true).foregroundStyle(FleetInk.green)
            FaceText(lines.removed, size, .medium, em: em, isTabular: true).foregroundStyle(FleetInk.red)
        }
        .fixedSize()
    }
}

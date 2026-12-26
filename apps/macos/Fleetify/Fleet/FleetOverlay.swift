import FleetifyCore
import SwiftUI

/// Shows what is made of a value while there is one, and fades it in and out.
/// What goes out stays as it was last.
private struct Lingers<Value, Content: View>: View {
    let value: Value?
    let seconds: Double
    /// Is told whether it is there, or goes out.
    @ViewBuilder let content: (Value, Bool) -> Content

    /// Not a state: to keep it must not draw anything anew.
    private final class Kept {
        var value: Value?
    }

    @State private var kept = Kept()
    @State private var isShown = false

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let shown = latest {
                content(shown, isShown)
                    .fadesAlone(Motion.Easing.ease.animation(seconds), isShown: isShown)
                    .allowsHitTesting(value != nil)
                    .accessibilityHidden(value == nil)
            }
        }
        // Its first frame is one without it, to come in from.
        .onChange(of: value != nil, initial: true) { _, isThere in isShown = isThere }
    }

    private var latest: Value? {
        if let value { kept.value = value }
        return kept.value
    }
}

// MARK: On the map

/// What lies over the map and moves with it: the way up, and what a station says.
struct FleetNotes: View {
    let map: FleetMapModel

    var body: some View {
        Lingers(value: map.up, seconds: 0.2) { up, _ in WayUpView(up: up, zoom: map.camera.zoom) { map.goUp() } }
        Lingers(value: map.station, seconds: 0.17) { side, isShown in
            SideView(side: side, zoom: map.camera.zoom, isShown: isShown)
        }
        .allowsHitTesting(false)
    }
}

/// The way up from what is selected.
private struct WayUpView: View {
    let up: FleetWayUp
    let zoom: CGFloat
    let go: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let height = 22 * zoom
        let shadow = TokenShadow(.black.opacity(0.5), y: 4 * zoom, blur: 12 * zoom, spread: -6 * zoom)
        Press(up.name, radius: height / 2, hint: "Up to \(up.name)", action: go) { isHovered in
            HStack(spacing: 5 * zoom) {
                Icon(.arrowUp, 11 * zoom, stroke: 2.4)
                if up.isHub { LogoMark(size: 13 * zoom) }
                Words(up.name, 13 * zoom)
            }
            .foregroundStyle(isHovered ? look.high : look.med)
            .padding(.leading, 7 * zoom)
            .padding(.trailing, 9 * zoom)
            .frame(height: height - 2)
            .onCard(
                radius: height / 2,
                isHovered ? look.srf2 : look.theme.color.surface.sidebar,
                line: look.theme.color.border.strong
            )
            .shadows([shadow], radius: height / 2)
        }
        .modifier(AsWideAs(most: 220 * zoom))
        .fixedSize()
        // On the left it ends where the line meets the node.
        .frame(width: 0, alignment: up.endsThere ? .trailing : .leading)
        .offset(x: up.at.x * zoom, y: up.at.y * zoom)
    }
}

/// What a station says of its side while the pointer is on it.
private struct SideView: View {
    private static let width: CGFloat = 210
    /// How many of the projects it names.
    private static let most = 9

    let side: FleetSide
    let zoom: CGFloat
    let isShown: Bool

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let radius = 12 * zoom
        let shadow = TokenShadow(.black.opacity(0.75), y: 18 * zoom, blur: 40 * zoom, spread: -16 * zoom)
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .bottom, spacing: 8 * zoom) {
                line(count(side.projects.count, "project"), 12, .semibold).foregroundStyle(look.high)
                line(count(Int(side.agents), "agent"), 11).foregroundStyle(look.ghost)
            }
            if !sums.isEmpty {
                Wrapped(gap: 10 * zoom, below: 2 * zoom) {
                    ForEach(sums, id: \.says) { line($0.says, 11).foregroundStyle($0.color) }
                }
                .padding(.top, 3 * zoom)
            }
            ForEach(Array(side.projects.prefix(Self.most).enumerated()), id: \.offset) { row($1) }
            look.ink(0.07)
                .frame(height: 1)
                .padding(.top, 9 * zoom)
            line("Click to bring this side into view", 10.5)
                .foregroundStyle(look.ghost)
                .padding(.top, 8 * zoom)
        }
        .padding(.horizontal, 12 * zoom)
        .padding(.vertical, 10 * zoom)
        .frame(width: Self.width * zoom - 2, alignment: .leading)
        .background(look.high.opacity(0.04))
        .onCard(radius: radius, look.theme.color.surface.card, line: look.ink(0.1))
        .shadows([shadow], radius: radius)
        .foregroundStyle(look.med)
        .fixedSize()
        // It comes down as it comes in, and goes up as it goes out.
        .animation(reduceMotion ? nil : Motion.Easing.ease.animation(0.17)) {
            $0.offset(y: isShown || reduceMotion ? 0 : -4 * zoom)
        }
        .offset(
            x: (side.isLeft ? side.at.x + 16 : side.at.x - 16 - Self.width) * zoom,
            y: (side.at.y + 44) * zoom
        )
    }

    private func count(_ count: Int, _ what: String) -> String { "\(count) \(what)\(count == 1 ? "" : "s")" }

    private var sums: [(says: String, color: Color)] {
        [
            (side.needs, side.needs == 1 ? "needs you" : "need you", FleetInk.amber),
            (side.failed, "failed", FleetInk.red),
            (side.working, "working", look.dim),
        ]
        .filter { $0.0 > 0 }
        .map { ("\($0.0) \($0.1)", $0.2) }
    }

    private func row(_ project: FleetProject) -> some View {
        HStack(spacing: 8 * zoom) {
            Circle().fill(color(of: project.standing)).frame(width: 6 * zoom, height: 6 * zoom)
            line(project.name, 12).frame(maxWidth: .infinity, alignment: .leading)
            line("\(project.agents)", 11).foregroundStyle(look.ghost).fixedSize()
        }
        .padding(.top, 7 * zoom)
    }

    private func color(of standing: FleetStanding) -> Color {
        FleetInk.urgent(standing) ?? (standing == .working ? look.high : look.ink(0.3))
    }

    private func line(_ text: String, _ size: CGFloat, _ weight: Font.Weight = .regular) -> some View {
        Text(verbatim: text)
            .font(.system(size: size * zoom, weight: weight))
            .monospacedDigit()
            .lineLimit(1)
    }
}

// MARK: Over the view

/// What stays where it is while the map moves: the chips that point at what waits
/// out of sight, what happened meanwhile, and what the map has to say.
struct FleetPills: View {
    private static let edges: [(edge: FleetEdge, turned: Double)] = [
        (.top, 0), (.right, 90), (.bottom, 180), (.left, 270),
    ]

    let map: FleetMapModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            ForEach(Self.edges, id: \.edge) { edge, turned in
                Lingers(value: map.chips.first { $0.edge == edge }, seconds: 0.25) { chip, _ in
                    ChipView(chip: chip, turned: turned) { map.next(of: chip.sessions) }
                }
            }
            ZStack(alignment: .top) {
                if let meanwhile = map.meanwhile {
                    MeanwhileView(all: meanwhile) { map.recenter() }
                }
                if let said = map.said {
                    // What is said next comes in anew.
                    SaidView(text: said.text).id(said.number)
                }
            }
            .padding(.top, 14)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        }
    }
}

private struct ChipView: View {
    private static let height: CGFloat = 26

    let chip: FleetChip
    let turned: Double
    let go: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let radius = Self.height / 2
        Press(chip.name, radius: radius, hint: "Waiting on you over there: show it", action: go) { isHovered in
            HStack(spacing: 6) {
                Icon(.arrowUp, 11, stroke: 2.6)
                    .rotationEffect(.degrees(turned))
                    .foregroundStyle(chip.isFailed ? FleetInk.red : FleetInk.amber)
                Words(chip.name, FleetSize.chip)
                if let more = chip.more {
                    Words(more, FleetSize.chip).monospacedDigit().foregroundStyle(look.dim).fixedSize()
                }
            }
            .foregroundStyle(look.high)
            .padding(.leading, 8)
            .padding(.trailing, 10)
            .frame(width: chip.width - 2, height: Self.height - 2, alignment: .leading)
            .onCard(
                radius: radius,
                isHovered ? look.srf2 : look.theme.color.surface.sidebar.opacity(0.92),
                line: look.theme.color.border.strong
            )
            .shadows([TokenShadow(.black.opacity(0.6), y: 6, blur: 18, spread: -8)], radius: radius)
        }
        .offset(x: chip.middle.x - chip.width / 2, y: chip.middle.y - radius)
    }
}

/// A pill that comes down from the map's top.
private struct Pill: ViewModifier {
    let strength: Double
    let seconds: Double
    let shadow: TokenShadow

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, 14)
            .frame(height: 28)
            .onCard(
                radius: 15,
                look.theme.color.surface.sidebar.opacity(strength),
                line: look.theme.color.border.strong
            )
            .shadows([shadow], radius: 15)
            .fixedSize()
            .comesIn(
                TokenCurve(x1: 0.2, y1: 0.7, x2: 0.2, y2: 1).animation(seconds),
                from: CGSize(width: 0, height: -4)
            )
    }
}

/// What happened while the window was out of sight.
private struct MeanwhileView: View {
    let all: FleetMeanwhile
    let go: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("While you were away", radius: 15, action: go) { _ in
            HStack(spacing: 10) {
                Words("While you were away:", 13).foregroundStyle(look.med)
                part(all.needs, all.needs == 1 ? "needs you" : "need you", FleetInk.amber)
                part(all.failed, "failed", FleetInk.red)
                part(all.finished, "finished", look.high)
            }
            .modifier(Pill(strength: 0.92, seconds: 0.35, shadow: shadow))
        }
    }

    private var shadow: TokenShadow { TokenShadow(.black.opacity(0.6), y: 8, blur: 24, spread: -12) }

    @ViewBuilder private func part(_ count: UInt32, _ what: String, _ color: Color) -> some View {
        if count > 0 { Words("\(count) \(what)", 13, .semibold).foregroundStyle(color) }
    }
}

private struct SaidView: View {
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        Words(text, 12)
            .foregroundStyle(look.med)
            .modifier(Pill(strength: 0.94, seconds: 0.25, shadow: shadow))
            .allowsHitTesting(false)
    }

    private var shadow: TokenShadow { TokenShadow(.black.opacity(0.6), y: 10, blur: 28, spread: -14) }
}

// MARK: Without Fleet

/// What stands where Fleet would, in a build that comes without it
/// (`fleet/fleet-unavailable.tsx`).
struct FleetUnavailable: View {
    private static let download = "https://github.com/fleetifydev/fleetify/releases/latest"
    private static let about = """
        This build runs your agents and sessions; Fleet, the orchestrator that plans and hands out work \
        across them, comes with the official app.
        """

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 8) {
            Line("Fleet is part of the official Fleetify app", 15, .medium).foregroundStyle(look.high)
            Paragraph(Self.about, 13)
                .foregroundStyle(look.low)
                .multilineTextAlignment(.center)
            Press("Download the official app", radius: 4, ring: .own) {
                openPage(Self.download)
            } content: { _ in
                HStack(spacing: 6) {
                    Icon(.download, 12)
                    Text(verbatim: "Download the official app")
                        .underline()
                        .font(.geist(12))
                        .frame(height: 18)
                }
                .foregroundStyle(look.high)
            }
            .padding(.top, 4)
        }
        .padding(24)
        .frame(maxWidth: 420)
    }
}

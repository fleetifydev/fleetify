import FleetifyCore
import SwiftUI

/// Fleet's page before there is an agent (`chat/landing-extras.tsx`): the
/// programs that this computer has on the left, ways to start on the right, and
/// lines from Fleetify's name to all of them.
struct FleetEmptyMap: View {
    /// What stays free under it for the composer.
    private static let under: CGFloat = 118
    /// Between the name in the middle and either side.
    private static let apart: CGFloat = 168

    let app: AppModel
    let map: FleetMapModel

    @State private var places = Places()
    @Environment(\.look) private var look

    /// Where the lines go to.
    struct Places: Equatable {
        var name = CGRect.zero
        var left: [Int: CGRect] = [:]
        var right: [Int: CGRect] = [:]
    }

    nonisolated fileprivate static let space = "empty map"

    var body: some View {
        HStack(spacing: 0) {
            agents.frame(maxWidth: .infinity, alignment: .trailing)
            name.padding(.horizontal, Self.apart)
            starts.frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 32)
        // In a narrow window its end is cut off. It must not make the page wider:
        // the composer is in the middle of that.
        .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .clipped()
        .background {
            EmptyMapLines(places: places)
                // From the middle to both sides.
                .comes(as: .wires, on: app.wayIn) { lines, isThere in
                    lines.mask { Rectangle().scaleEffect(x: isThere ? 1 : 0) }
                }
        }
        .coordinateSpace(.named(Self.space))
        .padding(.bottom, Self.under)
        .task { app.core.lookForAgents(anew: false) }
    }

    // MARK: The middle

    private var name: some View {
        HStack(spacing: 10) {
            LogoMark(size: 30)
            Text(verbatim: "Fleetify")
                .font(.system(size: 24, weight: .bold))
                .tracking(-0.026 * 24)
                .frame(height: 24)
        }
        .foregroundStyle(look.high)
        .fixedSize()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Self.space)) } action: { places.name = $0 }
        .landingPlace(of: app.wayIn, on: .empty)
        .accessibilityElement(children: .combine)
        .overlay(alignment: .bottom) {
            Color.clear
                .frame(height: 0)
                .overlay(alignment: .top) {
                    Paragraph(
                        "Talk to Fleetify. It starts the agents, keeps them moving and asks you when it needs you.", 13.5
                    )
                    .multilineTextAlignment(.center)
                    .foregroundStyle(look.dim)
                    .frame(width: 300)
                    .fixedSize()
                    .padding(.top, 12)
                    .comes(as: .words, on: app.wayIn)
                }
        }
    }

    // MARK: The user's programs

    private var agents: some View {
        let programs = map.talk.welcome.now.programs
        return VStack(alignment: .trailing, spacing: 14) {
            Line("Your agents", 11, .semibold)
                .foregroundStyle(look.dim)
                .padding(.bottom, 2)
                .comes(as: .title, on: app.wayIn)
            if let programs {
                if programs.isEmpty { none.modifier(Comes(nth: 0, from: 10, way: app.wayIn)).item(0, of: \.left, in: $places) }
                ForEach(Array(programs.enumerated()), id: \.element.id) { nth, program in
                    pill(program)
                        .modifier(Comes(nth: nth, from: 10, way: app.wayIn))
                        .item(nth, of: \.left, in: $places)
                }
            }
        }
        .onChange(of: programs?.count) { _, count in
            places.left = places.left.filter { $0.key < max(count ?? 0, 1) }
        }
    }

    private func pill(_ program: FleetProgram) -> some View {
        HStack(spacing: 9) {
            Logo(tool: program.id, size: 16).grayscale(1).opacity(0.85)
            Line(program.name, 12.5, .medium)
            Line(program.isSignedOut ? "Sign in" : "Ready", 11.5).foregroundStyle(look.dim)
        }
        .foregroundStyle(program.isSignedOut ? look.med : look.high)
        .fixedSize()
        .padding(.leading, 10)
        .padding(.trailing, 14)
        .frame(height: 34)
        .background {
            Capsule().fill(look.theme.color.surface.card).overlay { Capsule().fill(look.high.opacity(0.04)) }
        }
        .overlay { Capsule().strokeBorder(look.ink(0.09), lineWidth: 1) }
    }

    private var none: some View {
        HStack(spacing: 9) {
            Line("No agent installed yet", 12.5, .medium)
            Line("Settings → Agents", 11.5)
        }
        .foregroundStyle(look.dim)
        .fixedSize()
        .padding(.leading, 10)
        .padding(.trailing, 14)
        .frame(height: 34)
        .overlay { Capsule().strokeBorder(look.ink(0.16), style: StrokeStyle(lineWidth: 1, dash: [3, 3])) }
    }

    // MARK: Ways to start

    private var starts: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(Array(FleetStart.all.enumerated()), id: \.offset) { nth, start in
                button(start)
                    .modifier(Comes(nth: nth, from: -10, way: app.wayIn))
                    .item(nth, of: \.right, in: $places)
            }
        }
    }

    private func button(_ start: FleetStart) -> some View {
        Press(start.name, radius: 16) {
            start.begin(app, map)
        } content: { isHovered in
            HStack(spacing: 8) {
                Icon(start.icon, 13, stroke: 1.8).foregroundStyle(look.dim)
                Text(verbatim: start.name)
                    .font(.system(size: 12.5))
                    .tracking(-0.006 * 12.5)
            }
            .foregroundStyle(isHovered ? look.high : look.med)
            .fixedSize()
            .padding(.leading, 11)
            .padding(.trailing, 14)
            .frame(height: 32)
            .background(Capsule().fill(look.ink(isHovered ? 0.05 : 0)))
            .overlay {
                Capsule().strokeBorder(
                    look.ink(0.18), style: StrokeStyle(lineWidth: 1, dash: isHovered ? [] : [3, 3])
                )
            }
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
    }
}

/// A way to start with Fleet.
struct FleetStart {
    let name: String
    let icon: Glyph
    /// What it writes for the user. Without that it opens a new session.
    var text: String?

    static let all = [
        FleetStart(name: "Open a project", icon: .folderOpen),
        FleetStart(name: "Fix a bug", icon: .bug, text: "Fix the bug where "),
        FleetStart(name: "Build a feature", icon: .plus, text: "Build "),
        FleetStart(
            name: "Review my changes", icon: .check,
            text: "Review my uncommitted changes and tell me what to fix."
        ),
    ]

    @MainActor
    func begin(_ app: AppModel, _ map: FleetMapModel) {
        guard let text else { return app.newSession(from: .local) }
        let composer = map.talk.composer
        composer.act { $0.takeIn(text: text) }
        composer.focus()
    }
}

/// Has the item `nth` of a side come in as its line is there.
private struct Comes: ViewModifier {
    let nth: Int
    /// How far it is away at first.
    let from: CGFloat
    let way: WayIn?

    func body(content: Content) -> some View {
        content
            .comes(as: .itemMove(nth), on: way) { $0.offset(x: $1 ? 0 : from) }
            .comes(as: .item(nth), on: way)
    }
}

extension View {
    /// Notes where the line goes to that ends at this item.
    fileprivate func item(
        _ nth: Int, of side: WritableKeyPath<FleetEmptyMap.Places, [Int: CGRect]>,
        in places: Binding<FleetEmptyMap.Places>
    ) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(FleetEmptyMap.space)) } action: {
            places.wrappedValue[keyPath: side][nth] = $0
        }
    }
}

/// The lines from the name to each item: along to a spine, down that, and to
/// the item. Those to the programs are whole, the others dashed.
private struct EmptyMapLines: View {
    /// How far the lines keep from the name, and how long those are that go to
    /// each item.
    private static let clear: CGFloat = 14
    private static let branch: CGFloat = 28
    private static let dash: [CGFloat] = [3, 5]

    let places: FleetEmptyMap.Places

    @Environment(\.look) private var look
    @Environment(\.displayScale) private var pixels

    var body: some View {
        Canvas { canvas, _ in
            guard places.name != .zero else { return }
            let left = Array(places.left.values)
            if let edge = left.map(\.maxX).max() {
                let lines = lines(from: places.name.minX - Self.clear, spine: edge + Self.branch, to: left, \.maxX)
                for line in lines { canvas.stroke(line, with: .color(look.ink(0.14)), lineWidth: 1) }
            }
            let right = Array(places.right.values)
            if let edge = right.map(\.minX).min() {
                let style = StrokeStyle(lineWidth: 1, dash: Self.dash)
                let lines = lines(from: places.name.maxX + Self.clear, spine: edge - Self.branch, to: right, \.minX)
                for line in lines { canvas.stroke(line, with: .color(look.ink(0.17)), style: style) }
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func lines(
        from start: CGFloat, spine: CGFloat, to items: [CGRect], _ edge: KeyPath<CGRect, CGFloat>
    ) -> [Path] {
        let middle = places.name.midY
        let ys = items.map(\.midY) + [middle]
        let (top, bottom) = (ys.min() ?? middle, ys.max() ?? middle)
        let branches = items.map { line(spine, $0.midY, $0[keyPath: edge], $0.midY) }
        return [line(start, middle, spine, middle), line(spine, top, spine, bottom)] + branches
    }

    /// One that fills a whole row of points.
    private func line(_ x: CGFloat, _ y: CGFloat, _ endX: CGFloat, _ endY: CGFloat) -> Path {
        Path { path in
            path.move(to: CGPoint(x: onPixel(x, pixels) + 0.5, y: onPixel(y, pixels) + 0.5))
            path.addLine(to: CGPoint(x: onPixel(endX, pixels) + 0.5, y: onPixel(endY, pixels) + 0.5))
        }
    }
}

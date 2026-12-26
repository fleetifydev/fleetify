import AppKit
import FleetifyCore
import SwiftUI

/// What lies under the cards: the lines, and the stations where they part. While
/// agents work they are always moving, so they are drawn apart from the rest.
struct FleetWires: View {
    /// A station's ring: how far its line is from its middle, and how wide.
    private static let ring: (radius: CGFloat, line: CGFloat) = (4, 1.5)

    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        let (camera, wiring) = (map.camera, map.wiring)
        let page = look.theme.color.surface.page
        let mix = Mix(from: page, to: look.high)
        Canvas { context, _ in
            context.translateBy(x: camera.x, y: camera.y)
            context.scaleBy(x: camera.zoom, y: camera.zoom)
            for stroke in wiring.strokes where !stroke.pieces.isEmpty {
                let color = mix.color(stroke.share, stroke.opacity)
                context.stroke(stroke.path, with: .color(color), lineWidth: stroke.width)
            }
            for station in wiring.stations {
                let (radius, line) = (Self.ring.radius * station.scale, Self.ring.line * station.scale)
                let middle = CGPoint(x: station.at.x, y: station.at.y)
                let ring = Path(ellipseIn: CGRect(origin: middle, size: .zero).insetBy(dx: -radius, dy: -radius))
                context.fill(ring, with: .color(page.opacity(station.opacity)))
                context.stroke(ring, with: .color(mix.color(station.share, station.opacity)), lineWidth: line)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// The colours from one to another, as solid ones: lines that cross don't show
/// through each other.
private struct Mix {
    private let from: Color.Resolved
    private let to: Color.Resolved

    init(from: Color, to: Color) {
        // The design's colours are the same everywhere.
        let anywhere = EnvironmentValues()
        self.from = from.resolve(in: anywhere)
        self.to = to.resolve(in: anywhere)
    }

    func color(_ share: Double, _ opacity: Double) -> Color {
        func part(_ from: Float, _ to: Float) -> Double { Double(from) + Double(to - from) * share }
        return Color(
            .sRGB,
            red: part(from.red, to.red),
            green: part(from.green, to.green),
            blue: part(from.blue, to.blue),
            opacity: opacity
        )
    }
}

extension FleetStroke {
    fileprivate var path: Path {
        Path { path in
            path.move(to: from.point)
            for piece in pieces {
                switch piece {
                case .straight(let to): path.addLine(to: to.point)
                case .bend(let by, let to): path.addQuadCurve(to: to.point, control: by.point)
                }
            }
        }
    }
}

extension FleetPoint {
    var point: CGPoint { CGPoint(x: x, y: y) }
}

/// The hub's mark and name.
struct FleetHubView: View {
    let map: FleetMapModel
    let way: WayIn?

    /// The mark, the grid that it is drawn on, and the space to the name, px of
    /// the map.
    private static let mark: CGFloat = 30
    private static let grid: CGFloat = 24
    private static let gap: CGFloat = 9
    private static let name = "Fleetify"
    private static let size: CGFloat = 21
    private static let spacing: CGFloat = -0.025

    /// How wide the name is. The system's font sets its letters further apart the
    /// smaller they are, so it is no part of the size.
    private static func width(at size: CGFloat) -> CGFloat {
        let font = NSFont.systemFont(ofSize: size, weight: .bold)
        let width = (name as NSString).size(withAttributes: [.font: font]).width
        return width + spacing * size * CGFloat(name.count)
    }

    @Environment(\.look) private var look

    var body: some View {
        if let hub = map.wiring.hub {
            let k = map.camera.zoom * hub.scale
            let size = Self.size * k
            let word = Self.width(at: size)
            let left = hub.middle.x * map.camera.zoom - ((Self.mark + Self.gap) * k + word) / 2
            // The mark and the name have one middle, a little over the hub's.
            let line = hub.middle.y * map.camera.zoom - k
            let start = left + (Self.mark + Self.gap) * k
            ZStack(alignment: .topLeading) {
                if hub.glow > 0 {
                    ZStack(alignment: .topLeading) {
                        bars(hub, k, at: left, line, strength: hub.glow)
                        Rectangle()
                            .fill(look.high.opacity(hub.glow * 0.45))
                            .frame(width: word, height: 0.72 * size)
                            .offset(x: start, y: line - 0.36 * size)
                    }
                    .blur(radius: 5 * k)
                }
                bars(hub, k, at: left, line, strength: 1)
                Text(verbatim: Self.name)
                    .font(.system(size: size, weight: .bold))
                    .tracking(Self.spacing * size)
                    .foregroundStyle(look.high)
                    .fixedSize()
                    // It is wiped in, from its start.
                    .frame(width: word * hub.word, height: 1.3 * size, alignment: .leading)
                    .clipShape(Rectangle().inset(by: hub.word < 1 ? 0 : -size))
                    .opacity(hub.word)
                    .offset(x: start - (1 - hub.word) * 6 * k, y: line - 0.65 * size)
            }
            .opacity(hub.opacity)
            .overlay(alignment: .topLeading) {
                if let way {
                    Color.clear
                        .frame(width: (Self.mark + Self.gap) * k + word, height: Self.mark * k)
                        .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: {
                            way.lands(on: .map, at: $0)
                        }
                        .offset(x: left, y: line - Self.mark / 2 * k)
                }
            }
            .opacity(way?.hasLanded ?? true ? 1 : 0)
            .allowsHitTesting(false)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { map.press(.hub) }
        }
    }

    private func bars(_ hub: FleetHub, _ k: CGFloat, at left: CGFloat, _ line: CGFloat, strength: Double) -> some View {
        let unit = Self.mark / Self.grid * k
        let top = line - Self.mark / 2 * k
        return ForEach(Array(hub.bars.enumerated()), id: \.offset) { _, bar in
            Capsule()
                .fill(look.high.opacity(bar.opacity * strength))
                .frame(width: bar.width * unit, height: 3 * unit)
                .offset(x: left + 3 * unit, y: top + bar.y * unit)
        }
    }
}

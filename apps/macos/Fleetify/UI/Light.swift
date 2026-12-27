import SwiftUI

/// Words that a light runs over while something goes on
/// (`.thinking-shimmer-text`).
struct LitLine: View {
    /// How the light goes.
    private struct Way {
        /// How long it takes until it starts over.
        let takes: Double
        /// How wide it is, where the words are 1 wide.
        let wide: Double
        /// Where its middle is by then.
        let middle: (Double) -> Double
    }

    /// It comes in from the left, and goes twice as far as the words are wide.
    private static let shimmers = Way(takes: 2.7, wide: 0.48) { time in
        (time * 4).truncatingRemainder(dividingBy: 2) - 0.24
    }
    /// It goes over them once, slow at both ends of its way (`.status-sheen`).
    private static let sheen = Way(takes: 3.6, wide: 0.26) { time in
        4.16 * UnitCurve.easeInOut.value(at: time) - 1.58
    }

    private var way = Self.shimmers
    let says: String
    let size: CGFloat
    let weight: Font.Weight
    let spacing: CGFloat

    @State private var start = Date.now
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ says: String, _ size: CGFloat, _ weight: Font.Weight = .regular, spacing: CGFloat = 0) {
        self.says = says
        self.size = size
        self.weight = weight
        self.spacing = spacing
    }

    /// With a narrow light that goes over the words now and then.
    static func sheen(_ says: String, _ size: CGFloat) -> Self {
        var line = Self(says, size)
        line.way = sheen
        return line
    }

    var body: some View {
        line
            .foregroundStyle(look.ghost)
            .overlay {
                if !reduceMotion {
                    TimelineView(.animation(minimumInterval: 1.0 / 30)) { time in
                        let past = time.date.timeIntervalSince(start) / way.takes
                        let middle = way.middle(past.truncatingRemainder(dividingBy: 1))
                        line
                            .foregroundStyle(look.high.opacity(0.55))
                            .mask { light(middle) }
                    }
                    .accessibilityHidden(true)
                    .allowsHitTesting(false)
                }
            }
    }

    private var line: Line { Line(says, size, weight, spacing: spacing) }

    private func light(_ middle: Double) -> some View {
        GeometryReader { words in
            LinearGradient(colors: [.clear, .black, .clear], startPoint: .leading, endPoint: .trailing)
                .frame(width: words.size.width * way.wide)
                .offset(x: words.size.width * (middle - way.wide / 2))
        }
    }
}

/// The app's mark, whose lines light up one after the other while something goes
/// on (`.logo-glow`).
struct GlowingMark: View {
    private static let takes = 1.9

    let size: CGFloat

    @State private var start = Date.now
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if reduceMotion {
            LogoMark(size: size)
        } else {
            TimelineView(.animation(minimumInterval: 1.0 / 30)) { time in
                let past = time.date.timeIntervalSince(start)
                LogoMark(size: size, seen: [0, 1, 2].map { nth in
                    let turned = (past - 0.16 * nth) / Self.takes
                    return 0.4 + 0.6 * (1 - cos(2 * .pi * turned)) / 2
                })
            }
        }
    }
}

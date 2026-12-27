import SwiftUI

/// Words that a light runs over while something goes on
/// (`.thinking-shimmer-text`).
struct LitLine: View {
    /// It runs over them twice in this time.
    private static let runs = 2.7
    /// How wide it is, where the words are 1 wide.
    private static let wide = 0.48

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

    var body: some View {
        line
            .foregroundStyle(look.ghost)
            .overlay {
                if !reduceMotion {
                    TimelineView(.animation(minimumInterval: 1.0 / 30)) { time in
                        let past = time.date.timeIntervalSince(start) / Self.runs
                        // Its middle. It comes in from the left, and goes twice
                        // as far as the words are wide.
                        let middle = (past * 4).truncatingRemainder(dividingBy: 2) - Self.wide / 2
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
                .frame(width: words.size.width * Self.wide)
                .offset(x: words.size.width * (middle - Self.wide / 2))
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

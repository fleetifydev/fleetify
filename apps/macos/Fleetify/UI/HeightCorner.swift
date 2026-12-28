import SwiftUI

extension View {
    /// Has a field of several lines be `height` high at first, with so much room
    /// around its text. Its corner makes it higher or lower, to a line at least.
    func stretches(from height: CGFloat, line: CGFloat, _ room: EdgeInsets) -> some View {
        modifier(Stretches(first: height, line: line, room: room))
    }
}

private struct Stretches: ViewModifier {
    let first: CGFloat
    let line: CGFloat
    let room: EdgeInsets

    /// How high the user made it.
    @State private var height: CGFloat?

    func body(content: Content) -> some View {
        let height = height ?? first
        content
            .frame(height: height)
            .padding(room)
            .overlay(alignment: .bottomTrailing) { HeightCorner(height: $height, now: height, least: line) }
    }
}

/// The corner of a field, which makes it higher or lower.
struct HeightCorner: View {
    @Binding var height: CGFloat?
    /// How high the text's part of the field is, and at least.
    let now: CGFloat
    let least: CGFloat

    /// How high it was as the user took the corner.
    @State private var before: CGFloat?

    var body: some View {
        Grip()
            .contentShape(Rectangle())
            .pointer(.row)
            .gesture(
                // It moves along with the corner, whose own place is no measure.
                DragGesture(minimumDistance: 0, coordinateSpace: .named(Shell.space))
                    .onChanged { drag in
                        let start = before ?? now
                        before = start
                        height = max(least, start + drag.translation.height)
                    }
                    .onEnded { _ in before = nil }
            )
            .padding(1)
            .accessibilityHidden(true)
    }

    /// The two lines that a browser draws in the corner, each with a dark one
    /// beside it.
    private struct Grip: View {
        var body: some View {
            Canvas { context, size in
                func dot(_ from: Int, _ nth: Int, _ color: Color) {
                    let at = CGPoint(x: size.width + CGFloat(nth - from), y: size.height - CGFloat(3 + nth))
                    context.fill(Path(CGRect(origin: at, size: CGSize(width: 1, height: 1))), with: .color(color))
                }
                // How far each starts from the end, and how long it is.
                for (from, long) in [(8, 6), (4, 2)] {
                    for nth in 0...long { dot(from + 1, nth, .black.opacity(0.6)) }
                    for nth in 0..<long { dot(from, nth, .white.opacity(0.6)) }
                }
            }
            .frame(width: 15, height: 15)
        }
    }
}

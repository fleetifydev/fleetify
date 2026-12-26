import SwiftUI

extension TokenCurve {
    /// How far it is at `time`, both from 0 to 1.
    func value(at time: Double) -> Double {
        let start = UnitPoint(x: x1, y: y1), end = UnitPoint(x: x2, y: y2)
        return UnitCurve.bezier(startControlPoint: start, endControlPoint: end).value(at: time)
    }
}

extension View {
    /// Has it come in as it appears, over `animation`: from nothing, `offset`
    /// away and `scale` times its size. With reduced motion it is just there.
    func comesIn(
        _ animation: Animation,
        from offset: CGSize = .zero,
        scale: CGFloat = 1,
        anchor: UnitPoint = .center
    ) -> some View {
        modifier(ComesIn(animation: animation, offset: offset, scale: scale, anchor: anchor))
    }

    /// Animates what changes with `value`, unless motion is reduced.
    func moves<Value: Equatable>(_ animation: Animation, with value: Value) -> some View {
        modifier(Moves(animation: animation, value: value))
    }

    /// Fades it in and out, unless motion is reduced. Its place and its size
    /// change at once meanwhile. Without an animation it is there or gone.
    /// `hidden` is how strong it still is when it isn't shown.
    func fadesAlone(_ animation: Animation?, isShown: Bool, hidden: Double = 0) -> some View {
        modifier(Fades(animation: animation, isShown: isShown, hidden: hidden))
    }
}

private struct ComesIn: ViewModifier {
    let animation: Animation
    let offset: CGSize
    let scale: CGFloat
    let anchor: UnitPoint

    @State private var isThere = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let shown = isThere || reduceMotion
        content
            .scaleEffect(shown ? 1 : scale, anchor: anchor)
            .offset(shown ? .zero : offset)
            .opacity(shown ? 1 : 0)
            .onAppear {
                withAnimation(animation) { isThere = true }
            }
    }
}

private struct Moves<Value: Equatable>: ViewModifier {
    let animation: Animation
    let value: Value

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content.animation(reduceMotion ? nil : animation, value: value)
    }
}

private struct Fades: ViewModifier {
    let animation: Animation?
    let isShown: Bool
    let hidden: Double

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        content.animation(reduceMotion ? nil : animation) { $0.opacity(isShown ? 1 : hidden) }
    }
}

/// What folds away and back (`ui/collapse.tsx`): its height closes while it
/// fades and lifts a little.
struct Fold<Content: View>: View {
    let isOpen: Bool
    @ViewBuilder let content: Content

    @Environment(\.isUnfolded) private var isUnfolded

    var body: some View {
        content
            .environment(\.isUnfolded, isUnfolded && isOpen)
            .opacity(isOpen ? 1 : 0)
            .moves(Motion.Easing.ease.animation(0.22), with: isOpen)
            .offset(y: isOpen ? 0 : -4)
            .fixedSize(horizontal: false, vertical: true)
            .frame(height: isOpen ? nil : 0, alignment: .top)
            .clipped()
            .moves(Motion.Easing.snap.animation(0.3), with: isOpen)
            .allowsHitTesting(isOpen)
            .disabled(!isOpen)
            .accessibilityHidden(!isOpen)
    }
}

private struct IsUnfolded: EnvironmentKey {
    static let defaultValue = true
}

extension EnvironmentValues {
    /// Nothing around this is folded away.
    var isUnfolded: Bool {
        get { self[IsUnfolded.self] }
        set { self[IsUnfolded.self] = newValue }
    }
}

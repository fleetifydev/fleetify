import SwiftUI

extension TokenShadow {
    /// A shadow that no token has, as CSS's `box-shadow` writes it.
    init(_ color: Color, y: CGFloat = 0, blur: CGFloat = 0, spread: CGFloat = 0, inset: Bool = false) {
        self.init(color: color, x: 0, y: y, blur: blur, spread: spread, inset: inset)
    }
}

extension View {
    /// CSS's `box-shadow` around, or `inset` in, a box with corners of `radius`.
    /// The first is on top.
    func shadows(_ shadows: [TokenShadow], radius: CGFloat) -> some View {
        background(Outer(shadows: shadows.filter { !$0.inset }, radius: radius))
            .overlay(Inner(shadows: shadows.filter(\.inset), radius: radius))
    }
}

private struct Outer: View {
    let shadows: [TokenShadow]
    let radius: CGFloat

    var body: some View {
        // CSS leaves a shadow out where the box itself is, which shows when the
        // box is see-through.
        ZStack {
            ForEach(Array(shadows.reversed().enumerated()), id: \.offset) { _, shadow in
                box(max(0, radius + shadow.spread))
                    .fill(shadow.color)
                    .padding(-shadow.spread)
                    .blur(radius: shadow.blur / 2)
                    .offset(x: shadow.x, y: shadow.y)
            }
            box(radius).fill(.black).blendMode(.destinationOut)
        }
        .compositingGroup()
        .allowsHitTesting(false)
    }
}

private struct Inner: View {
    let shadows: [TokenShadow]
    let radius: CGFloat

    var body: some View {
        ForEach(Array(shadows.reversed().enumerated()), id: \.offset) { _, shadow in
            ZStack {
                box(radius).fill(shadow.color)
                box(max(0, radius - shadow.spread))
                    .fill(.black)
                    .padding(shadow.spread)
                    .blur(radius: shadow.blur / 2)
                    .offset(x: shadow.x, y: shadow.y)
                    .blendMode(.destinationOut)
            }
            .compositingGroup()
            .clipShape(box(radius))
        }
        .allowsHitTesting(false)
    }
}

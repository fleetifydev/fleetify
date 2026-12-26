import SwiftUI

/// One to pick.
struct RowChoice: Identifiable {
    let id: String
    let name: String
    let isPicked: Bool
}

/// The corners of a row of choices, a choice's, and the room beside its words.
struct RowShape {
    var radius: CGFloat = 8
    var inner: CGFloat = 5
    var beside: CGFloat = 14
    var size: CGFloat = 12
    var spacing: CGFloat = 0.3 / 12
}

/// Choices in a row, which goes on under itself where there is no room. The one
/// that is picked is white, in both themes.
struct PickRow<Mark: View>: View {
    let name: String
    var shape = RowShape()
    let choices: [RowChoice]
    var isEnabled = true
    let pick: @MainActor (String) -> Void
    @ViewBuilder let mark: (RowChoice) -> Mark

    @Environment(\.look) private var look

    var body: some View {
        Wrapped(gap: 2, isSnug: true) {
            ForEach(choices) { choice($0) }
        }
        .padding(3)
        .onCard(radius: shape.radius, look.srf2, line: look.line)
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(name)
    }

    private func choice(_ choice: RowChoice) -> some View {
        let isPicked = choice.isPicked
        let shadow = TokenShadow(.black.opacity(isPicked ? 0.15 : 0), y: 1, blur: 2)
        return Press(choice.name, radius: shape.inner, ring: .accent, pointer: isPicked ? .arrow : .hand) {
            if !isPicked { pick(choice.id) }
        } content: { _ in
            HStack(spacing: 7) {
                mark(choice)
                Line(choice.name, shape.size, .semibold, spacing: shape.spacing).fixedSize()
            }
            .foregroundStyle(isPicked ? inkOnWhite : look.low)
            .padding(.vertical, 5)
            .padding(.horizontal, shape.beside)
            .background(box(shape.inner).fill(.white.opacity(isPicked ? 1 : 0)))
            .shadows([shadow], radius: shape.inner)
            .moves(Motion.Easing.ease.animation(0.12), with: isPicked)
        }
        .disabled(!isEnabled && !isPicked)
        .opacity(isEnabled || isPicked ? 1 : 0.6)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }
}

extension PickRow where Mark == EmptyView {
    init(name: String, choices: [RowChoice], pick: @escaping @MainActor (String) -> Void) {
        self.init(name: name, choices: choices, pick: pick) { _ in EmptyView() }
    }
}

/// The words on what is white in both themes.
let inkOnWhite = rgb(0x0d0d0d)

import SwiftUI

/// One of a row of words.
struct Segment: Equatable {
    let id: String
    let name: String
    var hint: String?
    var isPicked = false
    var isLocked = false
    /// It is red once it is picked.
    var isRed = false
}

/// A row of words of which one is picked: a faint fill behind it glides over to
/// the next (`Seg` in `chat/run-panel.tsx`).
struct Segments: View {
    let options: [Segment]
    let pick: @MainActor (Segment) -> Void

    @Environment(\.look) private var look

    var body: some View {
        let picked = options.firstIndex { $0.isPicked }
        Shares(picked: picked) {
            box(6)
                .fill(look.pick(dark: look.ink(0.07), light: Color.black.opacity(0.06)))
                .opacity(picked == nil ? 0 : 1)
            ForEach(options, id: \.id) { word($0) }
        }
        .frame(height: 24)
        .moves(Motion.Easing.glide.animation(0.32), with: picked)
    }

    private func word(_ option: Segment) -> some View {
        Press(option.name, radius: 6, hint: option.hint) {
            pick(option)
        } content: { isHovered in
            HStack(spacing: 5) {
                if option.isLocked { Icon(.lock, 10, stroke: 2.2) }
                Words(option.name, Typography.Size.s12)
            }
            .foregroundStyle(color(option, isHovered))
            .moves(Motion.Easing.ease.animation(0.25), with: isHovered)
            .moves(Motion.Easing.ease.animation(0.25), with: option.isPicked)
            .padding(.horizontal, 6)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .opacity(option.isLocked ? 0.7 : 1)
        .accessibilityAddTraits(option.isPicked ? .isSelected : [])
    }

    private func color(_ option: Segment, _ isHovered: Bool) -> Color {
        if option.isPicked { return option.isRed ? rgb(0xf07878) : look.high }
        return isHovered && !option.isLocked ? look.med : look.dim
    }
}

/// Shares its width among what it holds as `flex: 1` does: equally, but none
/// gets less than it needs. The first lies behind the one that is picked.
private struct Shares: Layout {
    let picked: Int?

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let needs = needs(of: subviews)
        return CGSize(width: proposal.width ?? needs.reduce(0, +), height: proposal.height ?? 24)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        var x = bounds.minX
        for (nth, width) in shares(of: bounds.width, among: needs(of: subviews)).enumerated() {
            let size = ProposedViewSize(width: width, height: bounds.height)
            let place = CGPoint(x: x, y: bounds.minY)
            subviews[nth + 1].place(at: place, proposal: size)
            if nth == picked ?? 0 { subviews[0].place(at: place, proposal: size) }
            x += width
        }
    }

    private func needs(of subviews: Subviews) -> [CGFloat] {
        subviews.dropFirst().map { $0.sizeThatFits(ProposedViewSize(width: nil, height: nil)).width }
    }

    private func shares(of whole: CGFloat, among needs: [CGFloat]) -> [CGFloat] {
        var isFixed = needs.map { _ in false }
        while true {
            let fixed = zip(needs, isFixed).filter { $0.1 }
            let left = max(0, whole - fixed.reduce(0) { $0 + $1.0 })
            let share = left / CGFloat(max(1, needs.count - fixed.count))
            let short = needs.indices.filter { !isFixed[$0] && needs[$0] > share }
            if short.isEmpty { return zip(needs, isFixed).map { $0.1 ? $0.0 : share } }
            for nth in short { isFixed[nth] = true }
        }
    }
}

import AppKit
import SwiftUI

/// A block of a page, with the space it wants above and below.
struct Flow {
    var top: CGFloat = 0
    var bottom: CGFloat = 0
    let view: AnyView

    init(top: CGFloat = 0, bottom: CGFloat = 0, @ViewBuilder _ view: () -> some View) {
        self.top = top
        self.bottom = bottom
        self.view = AnyView(view())
    }
}

/// What two margins that meet come to, as CSS collapses them.
private func collapsed(_ one: CGFloat, _ other: CGFloat) -> CGFloat {
    max(one, other, 0) + min(one, other, 0)
}

/// Blocks below each other, as wide as their place. What the first and the last
/// want around them is left to what they stand in.
struct Stacked: View {
    let flows: [Flow]

    var top: CGFloat { flows.first?.top ?? 0 }
    var bottom: CGFloat { flows.last?.bottom ?? 0 }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(flows.enumerated()), id: \.offset) { nth, flow in
                flow.view
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.top, nth == 0 ? 0 : collapsed(flows[nth - 1].bottom, flow.top))
                    .place(nth)
            }
        }
    }
}

/// Blocks with the space that they want around them. The one below them also
/// has `below` to give.
struct Whole: View {
    let flows: [Flow]
    var below: CGFloat = 0

    var body: some View {
        let stacked = Stacked(flows: flows)
        stacked
            .padding(.top, max(stacked.top, 0))
            .padding(.bottom, max(collapsed(stacked.bottom, below), 0))
    }
}

// MARK: Unfolding

/// What unfolds below something. It is made only while it is open, or closes.
struct Unfold<Content: View>: View {
    let isOpen: Bool
    /// How its height changes, and how it fades with that, if it does.
    let height: Animation
    var fade: Animation?
    @ViewBuilder let content: () -> Content

    @State private var isThere: Bool
    /// All of it shows. What is cut off could still be pressed.
    @State private var isWhole: Bool
    @State private var part: CGFloat
    @State private var opacity: Double
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(isOpen: Bool, height: Animation, fade: Animation? = nil, @ViewBuilder content: @escaping () -> Content) {
        self.isOpen = isOpen
        self.height = height
        self.fade = fade
        self.content = content
        _isThere = State(initialValue: isOpen)
        _isWhole = State(initialValue: isOpen)
        _part = State(initialValue: isOpen ? 1 : 0)
        _opacity = State(initialValue: isOpen ? 1 : 0)
    }

    var body: some View {
        VStack(spacing: 0) {
            if isThere {
                UpperPart(part: part) {
                    content().frame(maxWidth: .infinity, alignment: .leading)
                }
                .opacity(fade == nil ? 1 : opacity)
                .clipShape(Sides(part: part))
                .allowsHitTesting(isWhole)
                .onAppear { move() }
            }
        }
        .onChange(of: isOpen) {
            // What isn't there yet moves as it appears.
            if isOpen, !isThere { isThere = true } else { move() }
        }
    }

    private func move() {
        let target: CGFloat = isOpen ? 1 : 0
        guard part != target else { return }
        guard !reduceMotion else {
            (part, opacity, isThere, isWhole) = (target, Double(target), isOpen, isOpen)
            return
        }
        isWhole = false
        if let fade { withAnimation(fade) { opacity = Double(target) } }
        withAnimation(height, completionCriteria: .logicallyComplete) {
            part = target
        } completion: {
            if !isOpen, part == 0 { isThere = false }
            // It may have turned around meanwhile, and be on its way still.
            if part == target { isWhole = isOpen }
        }
    }
}

/// The upper part of what it holds, which keeps its own height.
private struct UpperPart: Layout {
    var part: CGFloat

    var animatableData: CGFloat {
        get { part }
        set { part = newValue }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let whole = subviews.first?.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)) ?? .zero
        return CGSize(width: whole.width, height: whole.height * min(max(part, 0), 1))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: nil))
    }
}

/// Cuts what is above and below, but not what reaches out at the sides.
private struct Sides: Shape {
    /// How much of it shows. All of it isn't cut.
    var part: CGFloat

    var animatableData: CGFloat {
        get { part }
        set { part = newValue }
    }

    func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: -16, dy: part < 1 ? 0 : -16)) }
}

// MARK: What scrolls by itself

/// What is at most this high, and scrolls beyond that.
struct AtMost<Content: View>: View {
    let height: CGFloat
    /// Has it stay at its end, or go there.
    var scroll: PageScroll?
    @ViewBuilder let content: Content

    var body: some View {
        NoHigher(most: height) {
            ThinScroll { content.frame(maxWidth: .infinity, alignment: .leading).background(PressArea()).background {
                    if let scroll { HoldsScroll(scroll: scroll) }
                }
            }
                // What fits leaves the wheel to the page.
                .scrollBounceBehavior(.basedOnSize)
        }
    }
}

/// Gives what scrolls its content's height, up to `most`. Left alone, it takes
/// all the height it is offered.
private struct NoHigher: Layout {
    let most: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let whole = subviews.first?.sizeThatFits(ProposedViewSize(width: proposal.width, height: nil)) ?? .zero
        return CGSize(width: proposal.width ?? whole.width, height: min(whole.height, most))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

// MARK: As wide as it needs to be

/// Keeps something as wide as it needs to be, but no narrower than `least` and
/// no wider than `most`.
struct AsWideAs: ViewModifier {
    var least: CGFloat = 0
    let most: CGFloat

    func body(content: Content) -> some View {
        Limit(least: least, most: most) { content }
    }

    private struct Limit: Layout {
        let least: CGFloat
        let most: CGFloat

        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
            guard let view = subviews.first else { return .zero }
            let whole = view.sizeThatFits(ProposedViewSize(width: nil, height: proposal.height))
            let room = max(least, min(most, proposal.width ?? most))
            if whole.width >= least, whole.width <= room { return whole }
            let width = min(max(whole.width, least), room)
            return view.sizeThatFits(ProposedViewSize(width: width, height: proposal.height))
        }

        func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
            subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        }
    }
}

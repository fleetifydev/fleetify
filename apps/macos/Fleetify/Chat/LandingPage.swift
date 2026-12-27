import SwiftUI

/// The messages and the composer of a chat. One with nothing in it yet has the
/// composer in the middle of the page, under a line of its own; it docks to the
/// page's end with the first message (`chat/landing-layout.ts`).
struct LandingPage: View, Animatable {
    let app: AppModel
    let chat: ChatModel
    /// How much of the way to the page's end is behind the composer.
    var docked: CGFloat
    /// How much of the line over it shows.
    var greets: CGFloat

    /// How wide the composer's place is in the middle of a page, and at its end.
    private static let place: (middle: CGFloat, end: CGFloat) = (720, 2000)
    /// What is free at each side of it in the middle.
    private static let aside: CGFloat = 24

    nonisolated var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(docked, greets) }
        set { (docked, greets) = (newValue.first, newValue.second) }
    }

    var body: some View {
        let isLanding = chat.status.isLanding
        GeometryReader { page in
            let place = min(page.size.width, Self.place.middle + (Self.place.end - Self.place.middle) * docked)
            Docking(docked: docked) {
                Greeting()
                    .offset(y: -6 * docked)
                    .opacity(greets)
                    .allowsHitTesting(false)
                    .accessibilityHidden(!isLanding)
                ZStack {
                    if !isLanding { Transcript(chat: chat).id(ObjectIdentifier(chat)) }
                }
                ComposerView(
                    app: app, composer: chat.composer, draft: chat.draft, page: page.size,
                    room: place - 2 * Self.aside * (1 - docked)
                )
                .id(ObjectIdentifier(chat))
            }
        }
    }
}

/// What a new session is greeted with.
private struct Greeting: View {
    @Environment(\.look) private var look

    var body: some View {
        // The system's own face, not the app's.
        Text(verbatim: "What are we working on?")
            .font(.system(size: 28, weight: .semibold))
            .tracking(-0.028 * 28)
            .lineLimit(1)
            .foregroundStyle(look.high)
            .frame(height: 32)
            .padding(.bottom, Docking.greeting - 32)
            .frame(maxWidth: .infinity)
            .accessibilityAddTraits(.isHeader)
    }
}

/// Puts the greeting, the messages and the composer below each other. The page
/// shares what is free in it between the messages and what is around the rest.
private struct Docking: Layout {
    /// How high the greeting is with what is free under it, and how high its
    /// place can be.
    static let greeting: CGFloat = 50
    private static let highest: CGFloat = 80
    /// The header lies over the messages, but not over the greeting.
    private static let header: CGFloat = 44

    let docked: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGSize {
        CGSize(width: proposal.width ?? 0, height: proposal.height ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        guard subviews.count == 3 else { return }
        let up = 1 - docked
        let header = Self.header * up
        let greeting = min(Self.greeting, Self.highest * up)
        let composer = subviews[2].sizeThatFits(ProposedViewSize(width: bounds.width, height: nil)).height
        let free = max(0, bounds.height - header - greeting - composer)
        // The messages keep their share while they go: the composer sets out from
        // where it is.
        let share = free / (2 * up + docked)

        var y = bounds.minY + header + share * up
        let heights = [greeting, share * docked, composer]
        for (view, height) in zip(subviews, heights) {
            let size = ProposedViewSize(width: bounds.width, height: height)
            view.place(at: CGPoint(x: bounds.minX, y: y), proposal: size)
            y += height
        }
    }
}

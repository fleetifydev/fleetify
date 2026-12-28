import SwiftUI

/// The messages and the composer of a chat. One with nothing in it yet has the
/// composer in the middle of the page, under a line of its own; it docks to the
/// page's end with the first message (`chat/landing-layout.ts`).
struct LandingPage: View, Animatable {
    let app: AppModel
    let chat: ChatModel
    /// It is on another page, which has a header of its own.
    var isInside = false
    /// How much of the way to the page's end is behind the composer.
    var docked: CGFloat
    /// How much of the line over it shows.
    var greets: CGFloat

    nonisolated var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(docked, greets) }
        set { (docked, greets) = (newValue.first, newValue.second) }
    }

    var body: some View {
        let isLanding = chat.status.isLanding
        GeometryReader { page in
            Docking(docked: docked, greeting: Greeting.height, highest: Greeting.highest) {
                Greeting()
                    .offset(y: -6 * docked)
                    .opacity(greets)
                    .allowsHitTesting(false)
                    .accessibilityHidden(!isLanding)
                ZStack {
                    if !isLanding { Transcript(chat: chat, isBare: isInside).id(ObjectIdentifier(chat)) }
                }
                ComposerView(
                    app: app, composer: chat.composer, draft: chat.draft ?? chat.moving, page: page.size,
                    room: Docking.room(in: page.size.width, wide: docked), column: app.chatReads.style.column
                )
                .onChange(of: chat.status.isUnset, initial: true) { chat.showPlace(in: app) }
                .id(ObjectIdentifier(chat))
                .onChange(of: chat.composer.open) { _, open in
                    if open != .source { chat.endPicking() }
                }
            }
        }
    }
}

/// What a new session is greeted with.
private struct Greeting: View {
    /// How high it is with what is free under it, and how high its place can be.
    static let height: CGFloat = 50
    static let highest: CGFloat = 80

    @Environment(\.look) private var look

    var body: some View {
        GreetingTitle("What are we working on?")
            .padding(.bottom, Self.height - 32)
            .frame(maxWidth: .infinity)
    }
}

/// The large line of a greeting.
struct GreetingTitle: View {
    let says: String

    @Environment(\.look) private var look

    init(_ says: String) { self.says = says }

    var body: some View {
        // The system's own face, not the app's.
        Text(verbatim: says)
            .font(.system(size: 28, weight: .semibold))
            .tracking(-0.028 * 28)
            .lineLimit(1)
            .foregroundStyle(look.high)
            .frame(height: 32)
            .accessibilityAddTraits(.isHeader)
    }
}

/// Puts the greeting, the messages, the composer and what is under it below each
/// other. The page shares what is free in it between the messages and what is
/// around the rest.
struct Docking: Layout {
    /// How wide the composer's place is in the middle of a page, and at its end.
    private static let place: (middle: CGFloat, end: CGFloat) = (720, 2000)
    /// What is free at each side of it in the middle.
    private static let aside: CGFloat = 24
    /// The header lies over the messages, but not over the greeting.
    private static let header: CGFloat = 44

    let docked: CGFloat
    /// How high the greeting is with what is free under it, and how high its
    /// place can be.
    let greeting: CGFloat
    let highest: CGFloat
    /// How high the place of what is under the composer can be.
    var under: CGFloat = 0

    /// How much of a page's width the composer has, `wide` of the way from the
    /// middle to the end.
    static func room(in page: CGFloat, wide: CGFloat) -> CGFloat {
        min(page, place.middle + (place.end - place.middle) * wide) - 2 * aside * (1 - wide)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews _: Subviews, cache _: inout ()) -> CGSize {
        CGSize(width: proposal.width ?? 0, height: proposal.height ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        guard subviews.count >= 3 else { return }
        let up = 1 - docked
        let header = Self.header * up
        let greeting = min(greeting, highest * up)
        let whole = ProposedViewSize(width: bounds.width, height: nil)
        let composer = subviews[2].sizeThatFits(whole).height
        let below = subviews.count > 3 ? min(subviews[3].sizeThatFits(whole).height, under * up) : 0
        let free = max(0, bounds.height - header - greeting - composer - below)
        // The messages keep their share while they go: the composer sets out from
        // where it is.
        let share = free / (2 * up + docked)

        var y = bounds.minY + header + share * up
        let heights = [greeting, share * docked, composer, below]
        for (view, height) in zip(subviews, heights) {
            let size = ProposedViewSize(width: bounds.width, height: height)
            view.place(at: CGPoint(x: bounds.minX, y: y), proposal: size)
            y += height
        }
    }
}

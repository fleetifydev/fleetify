import FleetifyCore
import SwiftUI

/// Fleet's composer where it belongs, with what is over and under it: at the end
/// of the map, or on the page of Fleet's own chat, in its middle until something
/// was said (`chat/landing-layout.ts`).
struct FleetColumn: View {
    let app: AppModel
    let map: FleetMapModel
    /// How large the page is, and how wide the window.
    let page: CGSize
    let window: CGFloat

    @State private var place: Place
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// Where the composer is.
    fileprivate struct Place: Equatable {
        /// How much of the way to the page's end is behind it.
        var docked: CGFloat
        /// How much of the greeting over it shows.
        var greets: CGFloat
        /// How much it gets of the width that it has at the page's end.
        var wide: CGFloat

        static let middle = Place(docked: 0, greets: 1, wide: 0)
        static let end = Place(docked: 1, greets: 0, wide: 1)
        static let map = Place(docked: 1, greets: 0, wide: 0)

        @MainActor
        init(_ app: AppModel, _ talk: FleetTalk) {
            self = app.fleetKind != .talk ? .map : talk.isSilent ? .middle : .end
        }

        private init(docked: CGFloat, greets: CGFloat, wide: CGFloat) {
            (self.docked, self.greets, self.wide) = (docked, greets, wide)
        }
    }

    private struct Turn: Equatable {
        let to: Place
        let view: FleetView
    }

    init(app: AppModel, map: FleetMapModel, page: CGSize, window: CGFloat) {
        (self.app, self.map, self.page, self.window) = (app, map, page, window)
        _place = State(initialValue: Place(app, map.talk))
    }

    var body: some View {
        let here = Place(app, map.talk)
        Column(
            app: app, map: map, page: page, window: window, isGreeting: here == .middle,
            docked: place.docked, greets: place.greets, wide: place.wide
        )
        .onChange(of: Turn(to: here, view: app.fleetView)) { before, turn in
            // Between the map and the chat it goes along with those, else as in
            // every chat.
            let (now, isSwap) = (turn.to, before.view != turn.view)
            let ease = isSwap ? Motion.Easing.emphasized.animation(0.42) : Motion.Easing.ease.animation(0.3)
            let fade = isSwap ? ease : Motion.Easing.ease.animation(0.25)
            withAnimation(reduceMotion ? nil : ease) { (place.docked, place.wide) = (now.docked, now.wide) }
            withAnimation(reduceMotion ? nil : fade) { place.greets = now.greets }
        }
    }
}

private struct Column: View, Animatable {
    let app: AppModel
    let map: FleetMapModel
    let page: CGSize
    let window: CGFloat
    /// The composer is in the middle of the page, or on its way there.
    let isGreeting: Bool
    var docked: CGFloat
    var greets: CGFloat
    var wide: CGFloat

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    nonisolated var animatableData: AnimatablePair<CGFloat, AnimatablePair<CGFloat, CGFloat>> {
        get { AnimatablePair(docked, AnimatablePair(greets, wide)) }
        set { (docked, greets, wide) = (newValue.first, newValue.second.first, newValue.second.second) }
    }

    var body: some View {
        let talk = map.talk
        let hasChat = app.fleetKind == .talk && !talk.isSilent
        Docking(
            docked: docked, greeting: FleetHello.height, highest: FleetHello.highest, under: FleetWays.highest
        ) {
            ZStack(alignment: .top) {
                if greets > 0 { FleetHello() }
            }
            .frame(maxWidth: .infinity)
            .frame(maxHeight: .infinity, alignment: .top)
            .clipped()
            .offset(y: -6 * docked)
            .opacity(greets)
            .allowsHitTesting(false)
            .accessibilityHidden(!isGreeting)
            ZStack {
                if hasChat {
                    Transcript(chat: talk.chat)
                        .id(ObjectIdentifier(talk.chat))
                        .shows(talk.chat, of: app)
                        .transition(.fleetSwap(isReduced: reduceMotion))
                }
            }
            .moves(.default, with: app.fleetView)
            composer
            ZStack(alignment: .top) {
                if docked < 1 { FleetWays(app: app, map: map) }
            }
            .frame(maxWidth: .infinity)
            .frame(maxHeight: .infinity, alignment: .top)
            .clipped()
            .opacity(greets)
            .allowsHitTesting(isGreeting)
            .accessibilityHidden(!isGreeting)
        }
    }

    /// The composer, and what is asked over it.
    private var composer: some View {
        let talk = map.talk
        let kind = app.fleetKind
        return VStack(spacing: 0) {
            if kind == .map, map.front.inside == nil, talk.welcome.now.elsewhere > 0 {
                ElsewhereQuestion(welcome: talk.welcome)
                    .liesOver(map, as: .question)
                    .padding(.horizontal, 24)
                    .padding(.bottom, FleetTalk.apart)
            }
            ComposerView(
                app: app, composer: talk.composer, map: map, window: CGSize(width: window, height: page.height),
                page: page, room: Docking.room(in: page.width, wide: wide),
                beside: (1 - docked) * (FleetHello.height + FleetWays.highest)
            )
            .id(ObjectIdentifier(talk.composer))
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { talk.setHeight($0) }
            .padding(.bottom, kind == .empty ? FleetTalk.apart : 0)
        }
        .modifier(GivesWay(map: map))
    }
}

/// Has Fleet's composer go for the one that an agent's page has.
private struct GivesWay: ViewModifier {
    let map: FleetMapModel

    func body(content: Content) -> some View {
        let shows = map.dive.composer
        content
            .opacity(shows)
            .allowsHitTesting(shows > 0)
            .accessibilityHidden(shows == 0)
    }
}

extension AnyTransition {
    /// How Fleet's map and its chat take each other's place: one leaves a little
    /// smaller and softer, the other comes from a touch larger.
    @MainActor
    static func fleetSwap(isReduced: Bool) -> AnyTransition {
        guard !isReduced else { return .identity }
        return .asymmetric(
            insertion: .modifier(active: Swap(scale: 1.012), identity: Swap())
                .animation(Motion.Easing.emphasized.animation(0.42).delay(0.05)),
            removal: .modifier(active: Swap(scale: 0.985), identity: Swap())
                .animation(Motion.Easing.leave.animation(0.2))
        )
    }
}

private struct Swap: ViewModifier {
    var scale: CGFloat = 1

    func body(content: Content) -> some View {
        content
            .scaleEffect(scale)
            .blur(radius: scale == 1 ? 0 : 5)
            .opacity(scale == 1 ? 1 : 0)
    }
}

// MARK: Before anything was said

/// What stands over the composer (`LandingHeadline` in `chat/landing-extras.tsx`).
private struct FleetHello: View {
    static let height: CGFloat = 163.2
    static let highest: CGFloat = 180

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            LogoMark(size: 34).foregroundStyle(look.high)
            GreetingTitle("Talk to Fleetify").padding(.top, 18)
            Paragraph(
                "Say what you want built. Fleet starts the agents, keeps them moving and asks you when it needs you.",
                14
            )
            .multilineTextAlignment(.center)
            .foregroundStyle(look.dim)
            .frame(width: 470)
            .padding(.top, 9)
        }
        .padding(.top, 2)
        .fixedSize()
    }
}

/// What stands under it: ways to start, and the programs that this computer has
/// (`LandingStarts`).
private struct FleetWays: View {
    /// How high its place can be.
    static let highest: CGFloat = 160

    let app: AppModel
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            Wrapped(gap: 8, isCentered: true) {
                ForEach(Array(FleetStart.all.enumerated()), id: \.offset) { _, start in button(start) }
            }
            if let programs = map.talk.welcome.now.programs, !programs.isEmpty { agents(programs) }
        }
        .padding(.top, 14)
        .padding(.horizontal, 24)
        .frame(maxWidth: .infinity)
        .task { app.core.lookForAgents(anew: false) }
    }

    private func button(_ start: FleetStart) -> some View {
        Press(start.name, radius: 15) {
            start.begin(app, map)
        } content: { isHovered in
            HStack(spacing: 7) {
                Icon(start.icon, 13, stroke: 1.8).foregroundStyle(look.dim)
                Text(verbatim: start.name)
                    .font(.system(size: 12.5))
                    .tracking(-0.006 * 12.5)
            }
            .foregroundStyle(isHovered ? look.high : look.med)
            .fixedSize()
            .padding(.leading, 11)
            .padding(.trailing, 13)
            .frame(height: 30)
            .background(Capsule().fill(look.ink(isHovered ? 0.06 : 0)))
            .overlay { Capsule().strokeBorder(look.ink(0.1), lineWidth: 1) }
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
    }

    private func agents(_ programs: [FleetProgram]) -> some View {
        VStack(spacing: 9) {
            Line("Your agents", 11.5).foregroundStyle(look.ghost)
            Wrapped(gap: 18, isCentered: true, below: 6) {
                ForEach(programs, id: \.id) { program in
                    HStack(spacing: 7) {
                        Logo(tool: program.id, size: 14)
                            .grayscale(1)
                            .opacity(program.isSignedOut ? 0.55 : 0.85)
                        Line(program.name, 12.5)
                        if program.isSignedOut { Line("· sign in", 12.5).foregroundStyle(look.ghost) }
                    }
                    .foregroundStyle(program.isSignedOut ? look.dim : look.med)
                    .fixedSize()
                }
            }
        }
        .padding(.top, 28)
    }
}

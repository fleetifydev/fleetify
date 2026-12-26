import FleetifyCore
import SwiftUI

/// Fleet's map (`fleet/fleet-roots.tsx`): the agents' cards around the hub, by
/// project. Before there is one, it is what the user can start with. The
/// composer is under both.
struct FleetMapPage: View {
    let app: AppModel
    /// How wide the window is.
    let window: CGFloat

    /// Another visit is another map.
    @State private var map: FleetMapModel?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isUnderneath) private var isUnderneath

    var body: some View {
        GeometryReader { page in
            if let map {
                ZStack(alignment: .bottom) {
                    ZStack {
                        if app.activity.isOnMap {
                            FleetMapView(app: app, map: map)
                        } else if map.talk.composer.state.onMap?.hasSpoken == true {
                            Notice(notHere: "Fleet's chat")
                        } else {
                            FleetEmptyMap(app: app, map: map)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(.top, FleetHeader.height)
                    under(map, page.size)
                    if map.talk.welcome.now.tellsPlan {
                        FleetPlanNotice(welcome: map.talk.welcome)
                            .frame(maxHeight: .infinity, alignment: .top)
                            .padding(.top, FleetPlanNotice.top)
                    }
                }
                // Its views hand this very map its frames and its size.
                .id(ObjectIdentifier(map))
            }
        }
        .task {
            let map = FleetMapModel(core: app.core, isReduced: reduceMotion)
            map.setUnderneath(isUnderneath)
            self.map = map
            app.show(map)
            await map.follow()
            if app.fleetMap === map { app.fleetMap = nil }
        }
        .onChange(of: reduceMotion) { _, isReduced in map?.setReduced(isReduced) }
        .onChange(of: isUnderneath) { _, isUnderneath in map?.setUnderneath(isUnderneath) }
    }

    /// The composer, and what is asked over it.
    private func under(_ map: FleetMapModel, _ page: CGSize) -> some View {
        let talk = map.talk
        let hasMap = app.activity.isOnMap
        return VStack(spacing: 0) {
            if hasMap, talk.welcome.now.elsewhere > 0 {
                ElsewhereQuestion(welcome: talk.welcome)
                    .liesOver(map, as: .question)
                    .padding(.horizontal, 24)
                    .padding(.bottom, FleetTalk.apart)
            }
            ComposerView(
                app: app, composer: talk.composer, map: map, window: CGSize(width: window, height: page.height),
                page: page, room: min(page.width, 720) - 48
            )
            .id(ObjectIdentifier(talk.composer))
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { talk.setHeight($0) }
            .padding(.bottom, hasMap || talk.bar != nil ? 0 : FleetTalk.apart)
        }
    }
}

/// The map's name in the window's top row, and the button of Fleet's panel.
struct FleetHeader: View {
    static let height: CGFloat = 44

    let app: AppModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            Words("Fleet", 14, .medium, spacing: -0.01)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            if app.fleetMap?.talk.welcome.now.isEarly == true { FleetBadge().padding(.leading, 14) }
            if app.showsMap {
                Text(verbatim: "Fleet")
                    .font(.system(size: 13, weight: .semibold))
                    .tracking(-0.13)
                    .foregroundStyle(look.high)
                    .padding(.leading, 16)
                    .accessibilityHidden(true)
            }
            // The window moves by what is between.
            Spacer(minLength: 0).allowsHitTesting(false)
            Press("Show Fleet panel", radius: 7, hint: "Show Fleet panel") {
                app.notHereYet("Fleet's panel")
            } content: { isHovered in
                Icon(.panelRight, 16, stroke: 1.75)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 28, height: 28)
                    .background(box(7).fill(look.ink(isHovered ? 0.07 : 0)))
                    .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            }
        }
        .frame(height: Self.height)
    }
}

private struct FleetMapView: View {
    let app: AppModel
    let map: FleetMapModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            FleetWires(map: map)
            OnMap(map: map) { FleetNodes(map: map) }
            FleetSurface(map: map)
                .accessibilityHidden(true)
            OnMap(map: map) { FleetBodies(app: app, map: map) }
            OnMap(map: map) { FleetNotes(map: map) }
            FleetPills(map: map)
            FleetPanels(map: map)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { map.setPlace($0) }
    }
}

/// Holds what is on the map. Only this moves with the camera, a whole number of
/// the display's pixels at a time.
private struct OnMap<Content: View>: View {
    let map: FleetMapModel
    @ViewBuilder let content: Content

    @Environment(\.displayScale) private var pixels

    var body: some View {
        ZStack(alignment: .topLeading) { content }
            .offset(x: onPixel(map.camera.x, pixels), y: onPixel(map.camera.y, pixels))
    }
}

/// The nearest place where one of the display's pixels starts.
func onPixel(_ place: CGFloat, _ pixels: CGFloat) -> CGFloat {
    (place * pixels).rounded() / pixels
}

extension View {
    /// Puts this where the core says that it is on the map.
    func at(_ spot: FleetSpot, _ pixels: CGFloat, alignment: Alignment = .topLeading) -> some View {
        frame(width: spot.w, height: spot.h, alignment: alignment)
            .opacity(spot.opacity)
            .stepsBack(unless: spot.isKept)
            .offset(x: onPixel(spot.x, pixels), y: onPixel(spot.y, pixels))
    }

    /// Fades what the island's filter leaves out.
    func stepsBack(unless isKept: Bool) -> some View {
        fadesAlone(Motion.Easing.ease.animation(0.2), isShown: isKept, hidden: 0.22)
    }
}

/// The colours that the map marks a state with.
enum FleetInk {
    static let amber = rgb(0xfb923c)
    static let red = rgb(0xf87171)
    static let green = rgb(0x4ade80)

    /// What stands out about a state that asks for the user.
    static func urgent(_ standing: FleetStanding) -> Color? {
        switch standing {
        case .needs: amber
        case .failed: red
        case .working, .done: nil
        }
    }
}

// MARK: The nodes

/// The cards, the projects' names, the rows for what is finished, and the ring
/// around what is selected.
private struct FleetNodes: View {
    let map: FleetMapModel

    var body: some View {
        FleetHubView(map: map)
        ForEach(map.heads, id: \.key) { HeadView(head: $0, map: map) }
        ForEach(map.folds, id: \.key) { FoldView(fold: $0, map: map) }
        ForEach(map.cards, id: \.id) { card in
            if let face = map.faces[card.id] {
                FleetCardView(card: card, face: face, text: map.text, map: map)
                    .equatable()
                    // The card in the ring lies over the ring's shadow.
                    .zIndex(card.isSelected ? 2 : 0)
            }
        }
        FleetRingView(cursor: map.cursor, zoom: map.camera.zoom)
            .zIndex(1)
    }
}

/// The name over a stack of cards.
private struct HeadView: View {
    let head: FleetHead
    let map: FleetMapModel

    @Environment(\.look) private var look
    @Environment(\.displayScale) private var pixels

    var body: some View {
        let scale = head.spot.scale
        let isLead = head.count != nil
        HStack(spacing: 6 * scale) {
            if head.isLeft { count }
            if !head.isLeft { dot }
            Text(verbatim: head.name)
                .font(.system(size: FleetSize.head * scale, weight: .semibold))
                .foregroundStyle(head.isLit ? look.high : isLead ? look.dim : look.ghost)
            if head.isLeft { dot }
            if !head.isLeft { count }
        }
        .lineLimit(1)
        .fixedSize()
        .padding(.horizontal, 2 * scale)
        .at(head.spot, pixels, alignment: head.isLeft ? .trailing : .leading)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits([.isHeader, .isButton])
        .accessibilityAction { map.press(.head(key: head.key)) }
    }

    @ViewBuilder private var dot: some View {
        if let color = head.waits.flatMap(FleetInk.urgent) {
            let size = 5 * head.spot.scale
            Circle().fill(color).frame(width: size, height: size)
        }
    }

    @ViewBuilder private var count: some View {
        if let count = head.count {
            Text(verbatim: "\(count)")
                .font(.system(size: FleetSize.head * head.spot.scale))
                .monospacedDigit()
                .foregroundStyle(look.ghost)
        }
    }
}

/// The row for a project's finished sessions.
private struct FoldView: View {
    let fold: FleetFold
    let map: FleetMapModel

    @Environment(\.look) private var look
    @Environment(\.displayScale) private var pixels

    var body: some View {
        let scale = fold.spot.scale
        HStack(spacing: 5 * scale) {
            if !fold.isUnfolded { Icon(.check, 11 * scale, stroke: 2.4) }
            Text(verbatim: fold.text)
                .font(.system(size: FleetSize.head * scale))
                .lineLimit(1)
                .fixedSize()
        }
        .foregroundStyle(fold.isHovered ? look.high : look.ghost)
        .padding(.horizontal, 6 * scale)
        .at(fold.spot, pixels, alignment: .leading)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { map.press(.fold(key: fold.key)) }
    }
}

/// The ring around what is selected. It glides from one to the next.
private struct FleetRingView: View {
    let cursor: FleetCursor
    let zoom: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        if let at = cursor.at {
            let fade = Motion.Easing.ease.animation(0.28)
            let radius = 10 * zoom
            let depth = [
                TokenShadow(.black.opacity(0.8), y: 20 * zoom, blur: 44 * zoom, spread: -21 * zoom),
                TokenShadow(look.high.opacity(0.09), blur: 22 * zoom, spread: -3 * zoom),
            ]
            box(radius)
                .strokeBorder(look.high.opacity(0.22), lineWidth: zoom)
                .background {
                    // Only a card lies over it. It goes at once as the ring
                    // leaves, and comes slowly.
                    Color.clear
                        .shadows(depth, radius: radius)
                        .fadesAlone(cursor.hasArrived ? fade : nil, isShown: cursor.hasArrived)
                }
                .fadesAlone(fade, isShown: cursor.isOn)
                // The line is outside of what is selected.
                .frame(width: at.w + 2 * zoom, height: at.h + 2 * zoom)
                .offset(x: at.x - zoom, y: at.y - zoom)
                .allowsHitTesting(false)
        }
    }
}

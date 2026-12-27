import FleetifyCore
import SwiftUI

/// Fleet's page (`fleet/fleet-roots.tsx`): the agents' cards around the hub, by
/// project, and in front of them what the user dived into. Before there is an
/// agent, it is what they can start with, or Fleet's own chat, which is also
/// there when they want that. The composer is the same on all of them.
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
                let kind = app.fleetKind
                ZStack(alignment: .top) {
                    ZStack {
                        switch kind {
                        case .map: FleetMapView(app: app, map: map).transition(.fleetSwap(isReduced: reduceMotion))
                        case .empty: FleetEmptyMap(app: app, map: map).transition(.fleetSwap(isReduced: reduceMotion))
                        case .talk: Color.clear.allowsHitTesting(false)
                        }
                    }
                    .moves(.default, with: app.fleetView)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .padding(.top, FleetHeader.height)
                    FleetInsideView(app: app, map: map)
                        .padding(.top, FleetHeader.height)
                    FleetColumn(app: app, map: map, page: page.size, window: window)
                        .comes(as: .composerRise, on: app.wayIn) { $0.offset(y: $1 ? 0 : 6) }
                        .comes(as: .composer, on: app.wayIn)
                    if kind == .talk, !map.talk.isSilent { HeaderCover() }
                    if map.talk.welcome.now.tellsPlan, map.front.inside == nil {
                        FleetPlanNotice(welcome: map.talk.welcome)
                            .padding(.top, FleetPlanNotice.top)
                    }
                }
                .onChange(of: kind, initial: true) { _, kind in
                    map.setTalking(kind == .talk)
                    if kind == .talk {
                        map.talk.composer.focus()
                        app.wayIn?.landsNowhere()
                    }
                }
                .onChange(of: app.fleetView) { _, view in
                    if view == .map { map.takeKeyboard() }
                }
                // Its views hand this very map its frames and its size.
                .id(ObjectIdentifier(map))
            }
        }
        .task {
            let map = FleetMapModel(core: app.core, isReduced: reduceMotion)
            map.setUnderneath(isUnderneath)
            app.show(map)
            map.talk.composer.startsFocused = app.fleetKind == .talk
            self.map = map
            await map.follow()
            if app.fleetMap === map { app.fleetMap = nil }
        }
        .onChange(of: reduceMotion) { _, isReduced in map?.setReduced(isReduced) }
        .onChange(of: isUnderneath) { _, isUnderneath in map?.setUnderneath(isUnderneath) }
    }
}

/// Fleet's name in the window's top row, or whose page is in front of its map,
/// and the button of Fleet's panel.
struct FleetHeader: View {
    static let height: CGFloat = 44

    let app: AppModel

    @Environment(\.look) private var look

    var body: some View {
        Group {
            if let map = app.fleetMap, map.front.isDived {
                FleetInsideHeader(app: app, map: map) { panel }
            } else {
                name
            }
        }
        .frame(height: Self.height)
    }

    private var name: some View {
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
            panel
        }
    }

    private var panel: some View {
        let isOpen = app.isPanelOpen
        let name = isOpen ? "Hide Fleet panel" : "Show Fleet panel"
        return Press(name, radius: 7, hint: name) { app.togglePanel() } content: { isHovered in
            Icon(.panelRight, 16, stroke: 1.75)
                .foregroundStyle(isHovered || isOpen ? look.high : look.dim)
                .frame(width: 28, height: 28)
                .background(box(7).fill(look.ink(isHovered || isOpen ? 0.07 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
    }
}

private struct FleetMapView: View {
    let app: AppModel
    let map: FleetMapModel

    var body: some View {
        ZStack(alignment: .topLeading) {
            FleetWires(map: map).modifier(ComesCloser(map: map))
            OnMap(map: map) { FleetNodes(map: map, way: app.wayIn) }.modifier(ComesCloser(map: map))
            // It draws nothing, and gives the map its frames also behind a page.
            FleetSurface(map: map)
                .accessibilityHidden(true)
            OnMap(map: map) { FleetBodies(app: app, map: map) }.modifier(ComesCloser(map: map))
            OnMap(map: map) { FleetNotes(map: map) }.modifier(ComesCloser(map: map))
            Group {
                FleetPills(map: map)
                FleetPanels(map: map)
            }
            .modifier(ComesCloser(map: map))
        }
        .allowsHitTesting(map.front.inside == nil)
        .accessibilityHidden(map.front.isDived)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { map.setPlace($0) }
    }
}

/// Has a layer of the map get larger, and go, as the user dives into something
/// on it.
private struct ComesCloser: ViewModifier {
    let map: FleetMapModel

    func body(content: Content) -> some View {
        let (dive, field) = (map.dive, map.place.size)
        let anchor = UnitPoint(x: dive.at.x / max(field.width, 1), y: dive.at.y / max(field.height, 1))
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .scaleEffect(dive.scale, anchor: anchor)
            .opacity(dive.map)
            // Its fields don't get the keyboard behind a page.
            .disabled(map.front.isDived)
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
    /// What is Fleet's.
    static let blue = rgb(0x60a5fa)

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
    let way: WayIn?

    var body: some View {
        FleetHubView(map: map, way: way)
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

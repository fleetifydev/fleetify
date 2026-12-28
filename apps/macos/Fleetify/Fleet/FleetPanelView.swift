import AppKit
import FleetifyCore
import SwiftUI

/// A page with Fleet's panel at its right, against the window's edge
/// (`layout/app-shell.tsx`). While that opens or closes, the page makes room for
/// it, and it keeps its width.
struct FleetBeside<Page: View>: View {
    let app: AppModel
    /// How wide the window is.
    let window: CGFloat
    @ViewBuilder let page: Page

    /// How much of its way it has come, and how strong it is.
    @State private var slid: CGFloat = 0
    @State private var shows: CGFloat = 0
    /// It was open before Fleet's page was, and comes in by itself.
    @State private var comesIn = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Turn: Equatable {
        let isFleets: Bool
        let isOpen: Bool
        /// Another visit is another panel.
        let map: ObjectIdentifier?
    }

    var body: some View {
        let turn = Turn(
            isFleets: app.showsFleet, isOpen: app.showsPanel, map: app.fleetMap.map(ObjectIdentifier.init)
        )
        Beside(
            app: app, window: window, page: page, isOpen: turn.isOpen, comesIn: comesIn,
            slid: turn.isFleets ? slid : 0, shows: shows
        )
        .onChange(of: turn, initial: true) { before, now in
            let whole: CGFloat = now.isOpen ? 1 : 0
            if before.isFleets != now.isFleets || before == now {
                (slid, shows, comesIn) = (whole, whole, now.isOpen)
            } else if before.isOpen != now.isOpen {
                let isStill = reduceMotion
                withAnimation(isStill ? nil : Motion.Easing.snap.animation(0.3)) { slid = whole }
                withAnimation(isStill ? nil : Motion.Easing.ease.animation(0.24)) { shows = whole }
            }
            if now.isOpen { app.needPanel() }
            app.fleetMap?.panel?.setOpen(now.isOpen)
        }
    }
}

private struct Beside<Page: View>: View, Animatable {
    let app: AppModel
    let window: CGFloat
    let page: Page
    let isOpen: Bool
    let comesIn: Bool
    var slid: CGFloat
    var shows: CGFloat

    nonisolated var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(slid, shows) }
        set { (slid, shows) = (newValue.first, newValue.second) }
    }

    var body: some View {
        Aside(
            app: app, window: window, page: page, width: app.panelWidth(in: window), isOpen: isOpen, hasEdge: isOpen,
            slid: slid, shows: shows
        ) {
            if let map = app.fleetMap, let panel = map.panel {
                // Closed, it keeps what is typed in it and where it was.
                FleetPanelView(app: app, map: map, panel: panel, width: app.panelWidth(in: window))
                    .modifier(ComesAside(isComing: comesIn))
                    .id(ObjectIdentifier(panel))
            }
        }
    }
}

/// A panel beside the page, against the window's edge. It keeps its width while
/// it opens.
private struct Aside<Page: View, Panel: View>: View {
    /// How far it slides within its place as it opens.
    private static var slides: CGFloat { 14 }

    let app: AppModel
    let window: CGFloat
    let page: Page
    let width: CGFloat
    let isOpen: Bool
    /// Its width can be changed.
    let hasEdge: Bool
    let slid: CGFloat
    let shows: CGFloat
    @ViewBuilder let panel: Panel

    var body: some View {
        let takes = slid * width
        page
            // What is wider than the page ends at its edges.
            .clipShape(PageEdges(isCut: takes > 0))
            .padding(.trailing, takes)
            .overlay(alignment: .topTrailing) {
                panel
                    .frame(width: width)
                    .opacity(shows)
                    .offset(x: Self.slides * (1 - slid))
                    .frame(width: takes, alignment: .trailing)
                    .clipped()
                    .disabled(!isOpen)
                    .overlay(alignment: .leading) {
                        if hasEdge { PanelEdge(app: app, window: window) }
                    }
                    .allowsHitTesting(isOpen)
                    .accessibilityHidden(!isOpen)
                    // What is free between a page and the window's edge.
                    .padding(.trailing, 8)
            }
    }
}

/// The page, and what is open beside its chat.
struct WorkspaceBeside<Page: View>: View {
    let app: AppModel
    let window: CGFloat
    @ViewBuilder let page: Page

    /// How much of its way it has come, and how strong it is.
    @State private var slid: CGFloat = 0
    @State private var shows: CGFloat = 0
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Turn: Equatable {
        let isFleets: Bool
        let isOpen: Bool
    }

    /// The agent that the user is inside of on Fleet's map, also on the way out.
    private struct Inside: Equatable {
        let agent: String?
        let isThere: Bool

        @MainActor
        init(app: AppModel) {
            let front = app.showsFleet ? app.fleetMap?.front : nil
            agent = front?.inside?.agent
            isThere = front?.isDived == true && front?.hasLanded == true
        }
    }

    var body: some View {
        // Each of several chats has its own beside it.
        let turn = Turn(isFleets: app.showsFleet, isOpen: app.showsWorkspace && !app.isSplit)
        WorkspaceSlides(app: app, window: window, page: page, isOpen: turn.isOpen, slid: slid, shows: shows)
            .onChange(of: Inside(app: app), initial: true) { _, now in
                app.workspace.follow(now.agent, isThere: now.isThere)
            }
            .onChange(of: turn, initial: true) { before, now in
                let whole: CGFloat = now.isOpen ? 1 : 0
                // On another page it isn't there at once.
                let isStill = reduceMotion || before == now || before.isFleets != now.isFleets || app.beside == nil
                withAnimation(isStill ? nil : Motion.Easing.snap.animation(0.3)) { slid = whole }
                withAnimation(isStill ? nil : Motion.Easing.ease.animation(0.24)) { shows = whole }
            }
            .onChange(of: Agents(app: app)) { before, now in
                // An agent that begins to work shows by itself.
                guard before.chat == now.chat, before.isKnown, now.count > before.count, now.works else { return }
                app.workspace.open(.agent)
            }
    }
}

/// The agents that the one of the chat has started.
private struct Agents: Equatable {
    let chat: ObjectIdentifier?
    let isKnown: Bool
    let count: Int
    let works: Bool

    @MainActor
    init(app: AppModel) {
        // Beside an agent on Fleet's map they wait until the user looks, as today.
        let shown = app.showsFleet || app.isSplit ? nil : app.chat
        chat = shown.map(ObjectIdentifier.init)
        isKnown = shown?.status.loaded ?? false
        count = shown?.status.agents ?? 0
        works = shown?.status.agentWorks ?? false
    }
}

private struct WorkspaceSlides<Page: View>: View, Animatable {
    let app: AppModel
    let window: CGFloat
    let page: Page
    let isOpen: Bool
    var slid: CGFloat
    var shows: CGFloat

    nonisolated var animatableData: AnimatablePair<CGFloat, CGFloat> {
        get { AnimatablePair(slid, shows) }
        set { (slid, shows) = (newValue.first, newValue.second) }
    }

    var body: some View {
        Aside(
            app: app, window: window, page: page, width: app.workspaceWidth(in: window), isOpen: isOpen,
            hasEdge: isOpen && !app.hasWideWorkspace, slid: slid, shows: shows
        ) {
            if slid > 0, let chat = app.beside {
                WorkspacePanel(app: app, chat: chat, window: window, workspace: app.workspace)
            }
        }
    }
}

/// The page's place, or all that is around it too.
private struct PageEdges: Shape {
    let isCut: Bool

    nonisolated func path(in rect: CGRect) -> Path {
        Path(isCut ? rect : rect.insetBy(dx: -10_000, dy: -10_000))
    }
}

/// Has it come in from the right and grow, if it `isComing` as it appears.
private struct ComesAside: ViewModifier {
    let isComing: Bool

    @State private var isThere = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let shown = isThere || !isComing || reduceMotion
        content
            .scaleEffect(shown ? 1 : 0.985)
            .offset(x: shown ? 0 : 40)
            .opacity(shown ? 1 : 0)
            .onAppear {
                withAnimation(Motion.Easing.arrive.animation(0.22)) { isThere = true }
            }
    }
}

/// The edge that makes the panel wider or narrower.
private struct PanelEdge: View {
    let app: AppModel
    let window: CGFloat

    @State private var isHovered = false
    /// How wide it was as the drag began.
    @State private var before: CGFloat?
    @Environment(\.look) private var look

    var body: some View {
        Rectangle()
            .fill(isHovered || before != nil ? look.line : .clear)
            .frame(width: 6)
            .contentShape(Rectangle())
            .onHover { isHovered = $0 }
            .pointer(.column)
            .gesture(
                DragGesture(minimumDistance: 0, coordinateSpace: .named(Shell.space))
                    .onChanged { drag in
                        let width = before ?? app.panelWidth(in: window)
                        before = width
                        app.widenPanel(to: width - drag.translation.width, in: window)
                    }
                    .onEnded { _ in before = nil }
            )
            .accessibilityHidden(true)
    }
}

/// Fleet's panel: how the sessions stand, what they did and used, and what Fleet
/// is asked and keeps (`dashboard/fleet-panel`).
private struct FleetPanelView: View {
    /// What it keeps clear above, below and at its left.
    private static let around: CGFloat = 8

    let app: AppModel
    let map: FleetMapModel
    let panel: FleetPanelModel
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let page = panel.look?.page
        VStack(spacing: 0) {
            title
            ZStack {
                ThinScroll {
                    if let shown = panel.look { list(shown) }
                }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { panel.list = $0 }
                // It is where it was once the page is closed.
                .opacity(page == nil ? 1 : 0)
                .disabled(page != nil)
                .allowsHitTesting(page == nil)
                .accessibilityHidden(page != nil)
                if let page {
                    ThinScroll {
                        // Its borders are on both sides.
                        FleetSessionPageView(app: app, panel: panel, page: page, room: width - Self.around - 2)
                            .comesIn(Motion.Easing.arrive.animation(0.2), from: CGSize(width: 10, height: 0))
                    }
                    .id(panel.pages)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.line)
        .shadows(
            [TokenShadow(.black.opacity(0.3), y: 1, blur: 2), TokenShadow(.black.opacity(0.18), y: 4, blur: 12)],
            radius: 10
        )
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { panel.place = $0 }
        .padding([.top, .bottom, .leading], Self.around)
        .background(WindowSight { panel.setSeen($0) })
        // What it offers depends on that, and the core doesn't tell of it.
        .onChange(of: map.talk.composer.state.onMap?.mode.mode) { panel.catchUp() }
    }

    private var title: some View {
        HStack(spacing: 6) {
            Words("Fleet", 14, .bold, spacing: -0.025)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            Press("Hide Fleet", radius: 5, hint: "Hide Fleet") { app.togglePanel() } content: { isHovered in
                Icon(.x, 12)
                    .foregroundStyle(isHovered ? look.med : look.ghost)
                    .frame(width: 22, height: 22)
                    .background(box(5).fill(look.srf.opacity(isHovered ? 1 : 0)))
                    .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 43)
        .underlined(look)
    }

    @ViewBuilder
    private func list(_ shown: FleetPanelLook) -> some View {
        if shown.rows.isEmpty {
            nobody
        } else {
            VStack(alignment: .leading, spacing: 0) {
                strip(shown)
                if shown.hasFleet, !shown.remarks.isEmpty {
                    PanelRemarks(remarks: shown.remarks) { about in
                        switch about {
                        case .untouched: app.archiveIdle(panel.untouched)
                        case .waiting(let id): app.openChat(id)
                        case .shared: break
                        }
                    }
                }
                if !shown.router.isEmpty { PanelRouter(lines: shown.router) }
                if shown.hasFleet { PanelQuestions(panel: panel, asked: shown.questions) }
                PanelMemory(panel: panel, memory: shown.memory)
                PanelHeading("Sessions", shown.rows.count)
                ForEach(shown.rows, id: \.id) { row in
                    PanelSession(row: row) { panel.open(row.id) }
                        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                            panel.rows[row.id] = $0
                        }
                }
                if !shown.news.isEmpty {
                    PanelHeading("Recent activity", shown.news.count)
                    PanelNews(news: shown.news)
                }
            }
        }
    }

    /// The figures, and what is done to all sessions.
    private func strip(_ shown: FleetPanelLook) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            PanelFigures(figures: shown.figures)
            Wrapped(gap: 5) {
                if shown.hasFleet { PanelAct("Catch me up", .sparkles) { panel.catchMeUp() } }
                if shown.canStop {
                    PanelAct("Stop all", .circleStop, isUrgent: true) { app.stopAll(panel.running) }
                }
                if shown.canArchive { PanelAct("Archive idle", .archive) { app.archiveIdle(panel.untouched) } }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, 14)
        .padding(.bottom, 13)
        .padding(.horizontal, 14)
        .underlined(look)
    }

    /// What it says before there is an agent.
    private var nobody: some View {
        VStack(spacing: 7) {
            Icon(.fileText, 20, stroke: 1.5).foregroundStyle(look.ghost)
            Line("No agents yet.", 12).foregroundStyle(look.low)
            Line("Spawn one from the canvas to start.", 11).foregroundStyle(look.ghost)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 40)
        .padding(.horizontal, 16)
    }
}

extension AppModel {
    /// Has Fleet's page have a panel, which it keeps until the user leaves it.
    func needPanel() {
        guard let map = fleetMap, map.panel == nil else { return }
        map.panel = FleetPanelModel(core: core, map: map.core) { [weak self] in self?.tell($0, $1) }
    }
}

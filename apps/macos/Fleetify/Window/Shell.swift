import FleetifyCore
import SwiftUI

/// The whole window (`layout/app-shell.tsx`): the sidebar, the page beside it,
/// and what opens over both.
struct Shell: View {
    let model: AppModel

    /// The space that places in the window are in.
    nonisolated static let space = "window"

    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceTransparency) private var isOpaque

    private var sidebarWidth: CGFloat { model.showsSidebar ? model.sidebarWidth : 0 }

    var body: some View {
        GeometryReader { window in
            ZStack(alignment: .topLeading) {
                main(window.size)
                    .environment(\.isUnderneath, model.isAway)
                    .modifier(Kept(isUnder: model.isAway))
                    // The keyboard stays in what is over it.
                    .disabled(model.isUnderForm)
                if let library = model.library {
                    LibraryPage(app: model, library: library)
                        // The keyboard stays in the form.
                        .disabled(library.form != nil || model.isUnderForm)
                        .modifier(Kept(isUnder: model.settings != nil))
                    if let form = library.form {
                        ItemFormView(app: model, form: form, window: window.size.height)
                            .modifier(Kept(isUnder: model.settings != nil))
                            .id(ObjectIdentifier(form))
                    }
                }
                if let settings = model.settings {
                    SettingsPage(app: model, settings: settings)
                        // The keyboard stays in the form.
                        .disabled(model.pageForm != nil || model.palette != nil)
                }
                // What takes the whole window lies over the page's own bar.
                if model.isAway, let launch = model.launch { UpdateBar.afloat(launch) }
                if let form = model.remote?.form {
                    ServerFormView(app: model, form: form, window: window.size.height)
                        .id(ObjectIdentifier(form))
                }
                if let form = model.tools?.form {
                    ToolFormView(form: form, window: window.size.height)
                        // The keyboard stays in what is over it.
                        .disabled(model.tools?.bundle != nil)
                        .id(ObjectIdentifier(form))
                }
                if let bundle = model.tools?.bundle {
                    ToolBundleView(bundle: bundle, window: window.size.height)
                        .id(ObjectIdentifier(bundle))
                }
                if let gitHub = model.gitHub {
                    GitHubDialog(gitHub: gitHub, window: window.size.height)
                        .id(ObjectIdentifier(gitHub))
                }
                if let feedback = model.feedback {
                    FeedbackDialog(feedback: feedback, window: window.size.height)
                        .id(ObjectIdentifier(feedback))
                }
                if let form = model.pullForm {
                    PullDialog(form: form, window: window.size.height)
                        .id(ObjectIdentifier(form))
                }
                if let review = model.review {
                    ReviewDialog(app: model, review: review, window: window.size.height)
                        .id(ObjectIdentifier(review))
                }
                if let help = model.help {
                    HelpDialog(help: help, window: window.size.height)
                        .id(ObjectIdentifier(help))
                }
                if let prompts = model.prompts {
                    PromptsDialog(app: model, prompts: prompts, window: window.size.height)
                        .id(ObjectIdentifier(prompts))
                }
                if let share = model.sharing {
                    ShareDialog(app: model, share: share, window: window.size.width)
                        .id(ObjectIdentifier(share))
                }
                if let terminal = model.terminal {
                    ServerTerminalView(form: terminal, window: window.size)
                        .id(ObjectIdentifier(terminal))
                }
                WaitingNotice(app: model)
                    // The keyboard stays in what is over it.
                    .disabled(model.isUnderForm)
                if let menu = model.menu {
                    OpenMenu(model: model, menu: menu, window: window.size)
                }
                if let tour = model.tour {
                    TourView(tour: tour, window: window.size)
                }
                if let palette = model.palette {
                    PaletteView(app: model, palette: palette, window: window.size)
                        .id(ObjectIdentifier(palette))
                }
                if let question = model.syncQuestion {
                    SyncNotice(app: model, question: question)
                }
                if let dialog = model.dialog {
                    DialogView(dialog: dialog, agreed: model.agree, cancelled: model.cancelDialog)
                        .id(ObjectIdentifier(dialog))
                }
            }
            .environment(model)
            .coordinateSpace(.named(Self.space))
        }
        .ignoresSafeArea()
        .task { await model.follow() }
        .onChange(of: model.list.entries) { model.sessionsChanged() }
    }

    /// What is there while nothing takes the whole window.
    private func main(_ window: CGSize) -> some View {
        ZStack(alignment: .topLeading) {
            look.theme.color.surface.card
                .padding(.leading, sidebarWidth)
            WindowLight(window: window)
            HStack(spacing: 0) {
                if model.showsSidebar {
                    Sidebar(model: model)
                        .frame(width: model.sidebarWidth)
                        .tourSpot(.sidebar, in: model.spots)
                        .comes(as: .sidebar, on: model.wayIn)
                }
                PageArea(model: model, window: window.width)
            }
            if let row = model.rows.dragged {
                DraggedTitle(row: row, rows: model.rows)
            }
            if let id = model.rows.card {
                SessionCard(model: model, id: id, window: window)
                    .id(id)
            }
        }
    }
}

/// Keeps something as it is while what takes the whole window lies over it.
private struct Kept: ViewModifier {
    let isUnder: Bool

    func body(content: Content) -> some View {
        content
            .opacity(isUnder ? 0 : 1)
            .disabled(isUnder)
            .allowsHitTesting(!isUnder)
            .accessibilityHidden(isUnder)
    }
}

/// The faint light at the window's bottom right corner.
struct WindowLight: View {
    let window: CGSize

    @Environment(\.look) private var look

    var body: some View {
        let light = look.theme.color.glow
        // CSS: `radial-gradient(circle 34vmax at 106% 110%, light, transparent 70%)`.
        RadialGradient(
            stops: [.init(color: light, location: 0), .init(color: light.opacity(0), location: 1)],
            center: UnitPoint(x: 1.06, y: 1.1),
            startRadius: 0,
            endRadius: 0.34 * max(window.width, window.height) * 0.7
        )
        .allowsHitTesting(false)
    }
}

/// What the sidebar leads to: a chat, or a page. Those aren't here yet: each says
/// so. All have a header's place, by which the window moves.
private struct PageArea: View {
    let model: AppModel
    /// How wide the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            if let launch = model.launch {
                if launch.isNotKept { NotKeptBar(launch: launch) }
                UpdateBar(launch: launch)
            }
            FleetBeside(app: model, window: window) {
                WorkspaceBeside(app: model, window: window) { page }
            }
        }
        // The way in from the set-up ends on Fleet's page alone.
        .onChange(of: isElsewhere, initial: true) { _, isElsewhere in
            if isElsewhere { model.wayIn?.landsNowhere() }
        }
    }

    private var page: some View {
        ZStack(alignment: .topLeading) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.trailing, 8)
            // Each of several has its own.
            if !model.isSplit { DragArea().frame(height: 44) }
            if !model.showsSidebar {
                Press("Show sidebar", radius: 5, hint: "Show sidebar") {
                    model.toggleSidebar()
                } content: { _ in
                    Icon(.panelLeft, 14)
                        .foregroundStyle(look.dim)
                        .frame(width: 22, height: 22)
                }
                .padding(.leading, chat == nil && !model.showsFleet ? 84 : 100)
                .frame(height: 44)
            }
            if let chat, !model.isSplit {
                ChatHead(app: model, chat: chat, window: window, workspace: model.workspace)
                    .padding(.leading, model.showsSidebar ? 16 : 136)
                    .id(ObjectIdentifier(chat))
            }
            if model.showsFleet {
                FleetHeader(app: model)
                    .padding(.leading, model.showsSidebar ? 16 : 136)
                    .padding(.trailing, 18)
                    .comes(as: .header, on: model.wayIn)
                if model.isOnMap, let map = model.fleetMap {
                    FleetDockView(app: model, map: map, window: window)
                        .id(ObjectIdentifier(map))
                        .padding(.top, FleetDockView.top)
                        // In the middle of the page, which may be narrower.
                        .frame(minWidth: 0, maxWidth: .infinity)
                        .padding(.trailing, 8)
                }
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private var isElsewhere: Bool {
        if case .failed = model.start { return true }
        return model.start == .up && model.list.loaded && !model.showsFleet
    }

    private var chat: ChatModel? { model.start == .up ? model.chat : nil }

    @ViewBuilder private var content: some View {
        switch model.start {
        case .pending:
            Notice(title: "Starting…")
        case .failed(let why):
            Notice(title: "Fleetify's core didn't start", message: why)
        case .up:
            if model.isSplit {
                PaneGrid(app: model, window: window)
            } else if let chat = model.chat {
                ChatPage(app: model, chat: chat)
                    .overlay { DropPlace(app: model, session: chat.session) }
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                        model.chatFrame = $0
                    }
            } else {
                switch model.here.page {
                case .routines: if let routines = model.routines { RoutinesPage(app: model, routines: routines) }
                case .plugins: if let plugins = model.plugins { PluginsPage(app: model, plugins: plugins) }
                case .fleet: FleetPage(app: model, window: window)
                }
            }
        }
    }
}

/// Fleet as its map or as its chat.
private struct FleetPage: View {
    let app: AppModel
    /// How wide the window is.
    let window: CGFloat

    var body: some View {
        if app.activity.hasFleet {
            if app.showsFleet { FleetMapPage(app: app, window: window) }
        } else {
            // In the middle of what is below the window's top row.
            FleetUnavailable()
                .padding(.top, FleetHeader.height)
        }
    }
}

/// Words in the middle of a page.
struct Notice: View {
    let title: String
    let message: String?

    @Environment(\.look) private var look

    init(title: String, message: String? = nil) {
        self.title = title
        self.message = message
    }

    /// For a page that comes later.
    init(notHere what: String) {
        title = "\(what) isn't here yet"
        message = "This part of Fleetify hasn't moved to the native app so far."
    }

    var body: some View {
        VStack(spacing: 4) {
            Words(title, Typography.Body.size).foregroundStyle(look.med)
            if let message {
                Paragraph(message, Typography.Body.size)
                    .foregroundStyle(look.dim)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 420)
            }
        }
    }
}

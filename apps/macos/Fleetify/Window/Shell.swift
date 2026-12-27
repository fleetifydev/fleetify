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

    private var sidebarWidth: CGFloat { model.isSidebarOpen ? model.sidebarWidth : 0 }

    var body: some View {
        GeometryReader { window in
            let isUnder = model.settings != nil
            ZStack(alignment: .topLeading) {
                main(window.size)
                    .environment(\.isUnderneath, isUnder)
                    // It stays as it is until the settings are closed.
                    .opacity(isUnder ? 0 : 1)
                    .disabled(isUnder)
                    .allowsHitTesting(!isUnder)
                    .accessibilityHidden(isUnder)
                if let settings = model.settings {
                    SettingsPage(app: model, settings: settings)
                        // The keyboard stays in the form.
                        .disabled(model.pageForm != nil)
                }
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
                if let menu = model.menu {
                    OpenMenu(model: model, menu: menu, window: window.size)
                }
                if let dialog = model.dialog {
                    DialogView(model: model, dialog: dialog)
                        .id(ObjectIdentifier(dialog))
                }
            }
            .coordinateSpace(.named(Self.space))
        }
        .background(MainWindow(model: model))
        .ignoresSafeArea()
        .task { await model.follow() }
        .onChange(of: model.list.entries) { model.sessionsChanged() }
    }

    /// What is there while nothing takes the whole window.
    private func main(_ window: CGSize) -> some View {
        ZStack(alignment: .topLeading) {
            look.theme.color.surface.card
                .padding(.leading, sidebarWidth)
            Light(window: window)
            HStack(spacing: 0) {
                if model.isSidebarOpen {
                    Sidebar(model: model)
                        .frame(width: model.sidebarWidth)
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

/// The faint light at the window's bottom right corner.
private struct Light: View {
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
        ZStack(alignment: .topLeading) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(.trailing, 8)
            DragArea()
                .frame(height: 44)
            if !model.isSidebarOpen {
                Press("Show sidebar", radius: 5, hint: "Show sidebar") {
                    model.toggleSidebar()
                } content: { _ in
                    Icon(.panelLeft, 14)
                        .foregroundStyle(look.dim)
                        .frame(width: 22, height: 22)
                }
                .padding(.leading, chat == nil && !model.showsMap ? 84 : 100)
                .frame(height: 44)
            }
            if let chat {
                ChatHeader(app: model, chat: chat, window: window)
                    .padding(.leading, model.isSidebarOpen ? 16 : 136)
                    .padding(.trailing, 18)
                    .id(ObjectIdentifier(chat))
            }
            if model.showsMap {
                FleetHeader(app: model)
                    .padding(.leading, model.isSidebarOpen ? 16 : 136)
                    .padding(.trailing, 18)
                if let map = model.fleetMap {
                    FleetIslandView(app: model, map: map, window: window)
                        .id(ObjectIdentifier(map))
                        .padding(.top, FleetIslandView.top)
                        // In the middle of the page.
                        .frame(maxWidth: .infinity)
                        .padding(.trailing, 8)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var chat: ChatModel? { model.start == .up ? model.chat : nil }

    @ViewBuilder private var content: some View {
        switch model.start {
        case .pending:
            Notice(title: "Starting…")
        case .failed(let why):
            Notice(title: "Fleetify's core didn't start", message: why)
        case .up:
            if let chat = model.chat {
                ChatPage(app: model, chat: chat)
            } else {
                switch model.here.page {
                case .routines: Notice(notHere: "The Routines page")
                case .plugins: Notice(notHere: "The Plugins page")
                case .fleet: FleetPage(app: model)
                }
            }
        }
    }
}

/// Fleet as its map or as its chat. One fades into the other: it leaves a
/// little smaller and softer, the other comes from a touch larger.
private struct FleetPage: View {
    let app: AppModel

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if app.activity.hasFleet {
            ZStack {
                if app.showsMap {
                    FleetMapPage(app: app).transition(change)
                } else if app.fleetView == .map {
                    Notice(notHere: "Fleet's empty map").transition(change)
                } else {
                    Notice(notHere: "Fleet's chat").transition(change)
                }
            }
            .moves(.default, with: app.fleetView)
        } else {
            // In the middle of what is below the window's top row.
            FleetUnavailable()
                .padding(.top, FleetHeader.height)
        }
    }

    private var change: AnyTransition { reduceMotion ? .identity : .swap }
}

extension AnyTransition {
    @MainActor fileprivate static var swap: AnyTransition {
        .asymmetric(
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

/// Words in the middle of a page.
private struct Notice: View {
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

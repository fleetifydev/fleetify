import AppKit
import FleetifyCore
import Observation
import UniformTypeIdentifiers

/// Settings → Tools & MCPs: the MCP servers that every agent gets.
@MainActor
@Observable
final class ToolsModel {
    private(set) var now: McpServersState
    /// Where the servers are saved, once that is known.
    private(set) var file: String?
    /// What a server is added or changed with, while that is open.
    private(set) var form: ToolFormModel?
    /// The bundle that the user may install.
    private(set) var bundle: ToolBundleModel?
    /// The row of a server's menu that the keyboard is on.
    private(set) var lit: ToolAction?
    /// The sign-ins that go on, by server.
    @ObservationIgnored private var signing: [String: Task<Void, Never>] = [:]
    /// The user picks a bundle, or the one they picked is being read.
    @ObservationIgnored private var isPicking = false
    @ObservationIgnored private let updates: McpServersUpdates
    @ObservationIgnored private let core: Core

    /// How often a server is looked at while the user signs in to it, and how
    /// many times.
    private static let pause = 2.0
    private static let mostLooks = 90

    init(core: Core) {
        self.core = core
        updates = core.mcpServers()
        core.readMcpServers(quietly: false)
        now = updates.now(signing: [])
        Task { file = await core.mcpFile() }
    }

    /// Follows the servers until the task that calls this is cancelled. Nobody
    /// waits for a sign-in any more then.
    func follow() async {
        // The window may close and open again, which takes another one. What
        // changes from here on ends its wait, so that nothing is missed.
        let updates = core.mcpServers()
        look()
        await withTaskCancellationHandler {
            while await updates.next() { look() }
        } onCancel: {
            updates.close()
        }
        for waiting in signing.values { waiting.cancel() }
        signing = [:]
        look()
    }

    /// Takes what is known now. What was changed is, once the change returns.
    private func look() {
        let next = updates.now(signing: Array(signing.keys))
        guard next != now else { return }
        now = next
        for name in signing.keys where self[name] == nil {
            signing.removeValue(forKey: name)?.cancel()
        }
    }

    subscript(name: String) -> McpServerCard? { now.servers.first { $0.name == name } }

    func refresh() {
        guard !now.isRefreshing else { return }
        core.refreshMcpServers()
        look()
    }

    // MARK: One server

    /// Does what was picked in its menu.
    func act(_ action: ToolAction, on name: String, in app: AppModel) {
        guard self[name] != nil else { return }
        switch action {
        case .edit: edit(name)
        case .probe: probe(name)
        case .signIn: signIn(to: name, in: app)
        case .signOut: askToSignOut(of: name, in: app)
        case .delete: askToDelete(name, in: app)
        }
    }

    private func probe(_ name: String) {
        Task { _ = await core.lookAtMcpServer(name: name) }
    }

    private func askToDelete(_ name: String, in app: AppModel) {
        app.ask(
            Dialog(title: "Delete MCP server \"\(name)\"?", agree: "Delete", isDestructive: true) { [weak self] _ in
                Task {
                    guard let self else { return }
                    let why = await self.core.removeMcpServer(name: name)
                    self.look()
                    if let why { app.tell("Couldn't delete \"\(name)\"", why) }
                }
            }
        )
    }

    private func askToSignOut(of name: String, in app: AppModel) {
        app.ask(
            Dialog(title: "Sign out of \"\(name)\"?", agree: "Sign out") { [weak self] _ in
                Task {
                    guard let self else { return }
                    if let why = await self.core.signOutOfMcpServer(name: name) {
                        app.tell("Couldn't sign out of \"\(name)\"", why)
                    } else {
                        self.probe(name)
                    }
                }
            }
        )
    }

    /// Has the user sign in to a server in the browser, and waits for it. The
    /// server counts as looked at for that long.
    func signIn(to name: String, in app: AppModel) {
        signing[name]?.cancel()
        signing[name] = Task { [weak self, core] in
            let start = await core.signInToMcpServer(name: name)
            guard !Task.isCancelled else { return }
            let why: String?
            switch start {
            case .page(let address):
                why = openPage(address, tells: false) ? nil : "The server names no page that can be opened."
            case .refused(let reason): why = reason
            }
            if let why {
                self?.signedIn(to: name)
                app.tell("Couldn't sign in to \"\(name)\"", why)
                return
            }
            // What was found out about its sign-in is saved with it.
            core.readMcpServers(quietly: true)
            for _ in 0..<Self.mostLooks {
                guard await rest(Self.pause) else { return }
                let isOver = await core.lookAtMcpServer(name: name)
                guard !Task.isCancelled else { return }
                if isOver { break }
            }
            self?.signedIn(to: name)
        }
        look()
    }

    /// The sign-in is over, however it went.
    private func signedIn(to name: String) {
        signing[name] = nil
        look()
    }

    // MARK: Its menu

    /// What can be done with a server as it stands.
    func actions(on name: String) -> [ToolAction] {
        let server = self[name]
        return ToolAction.allCases.filter { action in
            switch action {
            case .signIn: server?.needsSignIn == true
            case .signOut: server?.hasSignIn == true
            case .edit, .probe, .delete: true
            }
        }
    }

    func turnMenu(of name: String, by button: CGRect, in app: AppModel) {
        if case .tool(name, _) = app.menu { return app.closeMenu() }
        lit = nil
        app.open(.tool(name, by: button))
    }

    /// The keyboard goes on to the next row, or `back` to the one before.
    func moveInMenu(of name: String, back: Bool) {
        let all = actions(on: name)
        guard let at = lit.flatMap(all.firstIndex) else {
            lit = back ? all.last : all.first
            return
        }
        lit = all[(at + (back ? all.count - 1 : 1)) % all.count]
    }

    // MARK: What opens over the page

    func add() { open(core.editMcpServer(name: nil), isNew: true) }

    private func edit(_ name: String) { open(core.editMcpServer(name: name), isNew: false) }

    private func open(_ edit: McpServerEdit?, isNew: Bool) {
        guard let edit else { return }
        form = ToolFormModel(edit: edit, kinds: core.mcpKinds(), isNew: isNew) { [weak self] in
            self?.form = nil
            self?.look()
        }
    }

    func openFile(in app: AppModel) {
        Task {
            if let why = await core.openMcpFile() { app.tell("Couldn't open the file", why) }
        }
    }

    /// Lets the user pick a bundle, and shows what it is.
    func pickBundle(in app: AppModel) {
        guard !isPicking, bundle == nil else { return }
        isPicking = true
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = false
        panel.canChooseDirectories = false
        panel.allowedContentTypes = ["mcpb", "dxt"].compactMap { UTType(filenameExtension: $0) }
        panel.begin { [weak self] answer in
            guard answer == .OK, let file = panel.urls.first else {
                self?.isPicking = false
                return
            }
            self?.readBundle(at: file.path(percentEncoded: false), in: app)
        }
    }

    private func readBundle(at path: String, in app: AppModel) {
        Task { [weak self, core] in
            let read = await core.readMcpBundle(path: path)
            self?.isPicking = false
            // The settings may show another page by now.
            guard let self, app.tools === self else { return }
            switch read {
            case .read(let bundle):
                self.bundle = ToolBundleModel(bundle: bundle) { [weak self] in
                    self?.bundle = nil
                    self?.look()
                }
            case .refused(let why): app.tell("Couldn't read the bundle", why)
            }
        }
    }
}

/// What a server's menu does.
enum ToolAction: String, CaseIterable {
    case edit = "Edit"
    case probe = "Test connection"
    case signIn = "Authenticate"
    case signOut = "Sign out"
    case delete = "Delete"

    var icon: Glyph {
        switch self {
        case .edit: .pencil
        case .probe: .refresh
        case .signIn: .logIn
        case .signOut: .logOut
        case .delete: .trash
        }
    }
}

extension AppModel {
    /// The page of the MCP servers, while it shows.
    var tools: ToolsModel? {
        if case .tools(let tools) = settings?.page { tools } else { nil }
    }
}

import AppKit
import FleetifyCore
import Observation

/// Settings → Remote: the user's servers, and what is done with them.
@MainActor
@Observable
final class RemoteModel {
    /// What a server's card knows besides the server.
    struct Card {
        /// What was asked for and isn't answered yet.
        var asked: Set<ServerDeed> = []
        /// Why something was refused.
        var notice: String?
        var showsOutput = false
    }

    let servers: ServersModel
    /// The hosts of the user's ssh config.
    private var hosts: [SshHost] = []
    private var cards: [String: Card] = [:]
    /// What a server is added or changed with, while that is open.
    private(set) var form: ServerFormModel?
    /// The row of a server's menu that the keyboard is on.
    private(set) var lit: ServerAction?
    @ObservationIgnored private let core: Core

    init(core: Core, servers: ServersModel) {
        self.core = core
        self.servers = servers
        servers.read()
        Task { hosts = await core.sshHosts() }
    }

    subscript(id: String) -> Card {
        get { cards[id] ?? Card() }
        set { cards[id] = newValue }
    }

    /// The hosts of the ssh config that aren't saved yet.
    var found: [String] {
        let saved = Set(servers.now.servers.compactMap(\.alias))
        return hosts.map(\.alias).filter { !saved.contains($0) }
    }

    // MARK: One server

    /// Does something about its connection. How it goes comes as its state.
    func run(_ deed: ServerDeed, on id: String) {
        self[id].notice = nil
        guard self[id].asked.insert(deed).inserted else { return }
        Task {
            let why = await core.runOnServer(deed: deed, id: id)
            self[id].asked.remove(deed)
            if let why { self[id].notice = why }
        }
    }

    func remove(_ id: String) {
        self[id].notice = nil
        Task {
            let why = await core.removeServer(id: id)
            servers.look()
            if let why { self[id].notice = why }
        }
    }

    /// Does what was picked in its menu.
    func act(_ action: ServerAction, on id: String, in app: AppModel) {
        guard let server = servers[id] else { return }
        switch action {
        case .edit: open(core.serverForm(id: id, host: nil), of: id)
        case .probe: run(.probe, on: id)
        case .terminal: app.openTerminal(on: id, name: server.name, for: .shell)
        case .remove:
            app.ask(
                Dialog(
                    title: "Remove \(server.name)?",
                    message: "Fleetify forgets this server. Nothing changes on the server itself.",
                    agree: "Remove",
                    isDestructive: true
                ) { [weak self] _ in self?.remove(id) }
            )
        }
    }

    // MARK: Its menu

    func turnMenu(of id: String, by button: CGRect, in app: AppModel) {
        if case .server(id, _) = app.menu { return app.closeMenu() }
        lit = nil
        app.open(.server(id, by: button))
    }

    /// The keyboard goes on to the next row, or `back` to the one before.
    func moveInMenu(back: Bool) {
        let all = ServerAction.allCases
        guard let at = lit.flatMap(all.firstIndex) else {
            lit = back ? all.last : all.first
            return
        }
        lit = all[(at + (back ? all.count - 1 : 1)) % all.count]
    }

    // MARK: The form

    /// Asks for a new server, at a host of the ssh config where one is given.
    func add(_ host: String? = nil) {
        open(core.serverForm(id: nil, host: host), of: nil)
    }

    private func open(_ filled: ServerForm?, of id: String?) {
        guard let filled else { return }
        form = ServerFormModel(core: core, id: id, form: filled) { [weak self] in
            self?.form = nil
            self?.servers.look()
        }
    }
}

/// What a server's menu does.
enum ServerAction: String, CaseIterable {
    case edit = "Edit"
    case probe = "Probe again"
    case terminal = "Open terminal"
    case remove = "Remove"

    var icon: Glyph {
        switch self {
        case .edit: .pencil
        case .probe: .refresh
        case .terminal: .terminalFrame
        case .remove: .trash
        }
    }
}

extension AppModel {
    /// The page of the servers, while it shows.
    var remote: RemoteModel? {
        if case .remote(let remote) = settings?.page { remote } else { nil }
    }
}

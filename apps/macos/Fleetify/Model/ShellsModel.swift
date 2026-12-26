import FleetifyCore
import Observation

/// The terminals of a session, for as long as their view is open.
@MainActor
@Observable
final class ShellsModel {
    let session: String
    private(set) var all: [TerminalShell] = []
    private(set) var front: UInt32 = 0
    /// The terminals by their IDs, each from when it is first shown.
    private(set) var terminals: [UInt32: TerminalModel] = [:]
    /// Those whose program ended.
    private(set) var ended: Set<UInt32> = []
    /// Which one gets another name, and what is typed for it.
    private(set) var renamed: UInt32?
    var typed = ""
    /// The user did something with them, so the one that shows gets the keyboard.
    @ObservationIgnored var takesKeyboard = false
    @ObservationIgnored private let own = SessionShells()
    @ObservationIgnored private let core: Core
    @ObservationIgnored private let folder: (@MainActor () -> String?)?

    /// `folder` is where a session works that isn't started yet.
    init(core: Core, session: String, folder: (@MainActor () -> String?)? = nil) {
        (self.core, self.session, self.folder) = (core, session, folder)
        look()
    }

    var shown: TerminalModel? { terminals[front] }

    private func look() {
        (all, front) = (own.all(), own.front())
        if front != 0, terminals[front] == nil { terminals[front] = made(front) }
    }

    private func made(_ id: UInt32) -> TerminalModel {
        TerminalModel(
            open: { [core, session, folder] start in
                core.sessionTerminal(
                    sessionId: session, folder: folder?(), size: start.size, isDark: start.isDark, ground: start.ground
                )
            },
            ended: { [weak self] _ in self?.ended.insert(id) }
        )
    }

    func add() {
        takesKeyboard = true
        own.add()
        look()
    }

    func show(_ id: UInt32) {
        takesKeyboard = true
        own.show(id: id)
        look()
    }

    /// Ends the program of the one that shows and starts it anew.
    func restart() {
        takesKeyboard = true
        terminals[front]?.close()
        ended.remove(front)
        terminals[front] = made(front)
    }

    /// Closes one, which ends its program. Whether none is left.
    func close(_ id: UInt32) -> Bool {
        terminals.removeValue(forKey: id)?.close()
        ended.remove(id)
        if renamed == id { renamed = nil }
        let isEmpty = own.close(id: id)
        look()
        return isEmpty
    }

    func closeAll() {
        for terminal in terminals.values { terminal.close() }
        terminals = [:]
    }

    func startRenaming(_ id: UInt32) {
        guard let shell = all.first(where: { $0.id == id }) else { return }
        (renamed, typed) = (id, shell.name)
    }

    func keepName() {
        guard let renamed else { return }
        self.renamed = nil
        own.rename(id: renamed, name: typed)
        look()
    }

    func leaveName() { renamed = nil }
}

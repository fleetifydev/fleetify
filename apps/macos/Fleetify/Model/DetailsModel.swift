import AppKit
import FleetifyCore
import Observation

/// The details of a session while they show beside its chat
/// (`SessionDetailsPanel` in `session-details.tsx`).
@MainActor
@Observable
final class DetailsModel {
    private(set) var sections: [DetailSection] = []
    /// What the calls that are open show.
    private(set) var parts: [String: [DetailPart]] = [:]
    /// The sections, rows and calls that are open.
    private(set) var open: Set<String> = []
    /// The lists of calls that show all of them.
    private(set) var whole: Set<String> = []
    /// The user's rules for the session, while they are written.
    var rules: String?

    /// How the ID of a call starts that is in a list of commands.
    static let command = "$ "

    @ObservationIgnored let app: AppModel
    @ObservationIgnored private let chat: ChatModel
    @ObservationIgnored private var core: DetailsBook

    init(app: AppModel, chat: ChatModel) {
        (self.app, self.chat) = (app, chat)
        core = chat.composer.core.details()
        read()
        app.details = self
    }

    /// Goes on until the task that calls this is cancelled.
    func follow() async {
        while !Task.isCancelled {
            let book = core
            let goesOn = await withTaskCancellationHandler {
                await book.next()
            } onCancel: {
                // Rust doesn't hear of the cancellation: this ends the wait.
                book.close()
            }
            if goesOn { read() } else if book === core { return }
        }
    }

    /// The chat changed, which may be nothing for this.
    func look() {
        if core.hasNews(composer: chat.composer.core) { read() }
    }

    /// Makes what shows anew.
    func read() {
        let composer = chat.composer.core
        if !core.isOf(composer: composer) {
            core.close()
            core = composer.details()
        }
        let next = core.sections(composer: composer, servedAt: app.core.devServer(sessionId: chat.session))
        if next != sections { sections = next }
        for id in parts.keys {
            let now = read(call: id)
            if now != parts[id] { parts[id] = now }
        }
        if let why = core.trouble() { app.tell("Couldn't change the session", why) }
    }

    func turn(_ key: String) {
        if open.remove(key) == nil { open.insert(key) }
    }

    func turn(_ key: String, call id: String) {
        if parts[id] == nil { parts[id] = read(call: id) }
        turn(key)
    }

    /// Reads what a call opens onto: in a list of commands, whose ID begins with
    /// `$ `, as a terminal has it.
    private func read(call id: String) -> [DetailPart] {
        let composer = chat.composer.core
        if id.hasPrefix(Self.command) {
            return core.terminalOf(composer: composer, id: String(id.dropFirst(Self.command.count)))
        }
        return core.partsOf(composer: composer, id: id)
    }

    func turnWhole(_ key: String) {
        if whole.remove(key) == nil { whole.insert(key) }
    }

    func run(_ deed: DetailDeed) {
        switch deed {
        case .openFolder(let path): app.core.openFolder(folder: path)
        case .showFile(let path): app.core.showFolder(folder: path)
        case .openPage(let url): show(url)
        case .openFile(let path): app.openFile(path)
        case .openSession(let id): app.open(id)
        case .openRun(let id): app.workspace.openRun(of: id, in: chat.session)
        case .openMemories: app.workspace.open(.memories)
        case .openChanges: app.workspace.open(.changes)
        case .openServer(let address):
            app.workspace.needBrowser()
            app.workspace.browser?.addServer(address, to: chat.session)
            app.workspace.open(.browser)
        case .manageConnectors: app.openSettings(.tools)
        case .createPull:
            if chat.composer.state.place?.pulls.making?.button.canPress == true { chat.composer.show(.making) }
        case .refreshPull: core.refreshPull()
        case .editRules: rules = rules == nil ? core.rules() : nil
        case .copy(let text): copyToPasteboard(text)
        }
    }

    func show(_ url: String) {
        if let url = URL(string: url) { NSWorkspace.shared.open(url) }
    }

    func saveRules() {
        if let rules { core.saveRules(rules: rules) }
        rules = nil
    }

    func openSettings() { app.openSettings() }

    func markReady() { core.markReady() }

    func compact() { chat.composer.act { $0.compact() } }
}

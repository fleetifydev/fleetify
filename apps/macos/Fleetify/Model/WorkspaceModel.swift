import AppKit
import FleetifyCore
import Observation

/// What is open beside a chat: one for all sessions, for as long as the app
/// runs.
@MainActor
@Observable
final class WorkspaceModel {
    private(set) var now: WorkspaceLook
    /// The terminals of each session, for as long as their view is open.
    private(set) var shells: [String: ShellsModel] = [:]
    /// How large a terminal's letters are.
    private(set) var letters: UInt8
    /// The run of an agent that shows, for as long as that one does.
    private(set) var run: Run?
    /// What is asked about a session beside its chat.
    private(set) var side: SideChatModel?
    /// What goes on beside a chat, for as long as that shows.
    private(set) var tasks: TasksModel?
    /// What the agent of a session remembers.
    private(set) var memories: MemoriesModel?
    /// What the folder of a session has changed.
    private(set) var changes: ChangesModel?
    /// The files of a session's folder.
    private(set) var files: FilesModel?
    /// The browser, for as long as its view is open.
    private(set) var browser: BrowserModel?
    @ObservationIgnored private let core: Core
    @ObservationIgnored private let own: Workspace

    /// What an agent does that the one of a session started.
    struct Run {
        let session: String
        let agent: String
        let chat: ChatModel
    }

    init(core: Core) {
        self.core = core
        own = core.workspace()
        now = own.look()
        letters = core.terminalLetters()
    }

    /// Changes which views are open.
    func change(_ change: (Workspace) -> Void) {
        change(own)
        look()
    }

    /// Goes on beside the agent that the user is inside of on Fleet's map, or
    /// beside the chats without one. Its page `isThere` once the way in is over,
    /// and until the way out begins.
    func follow(_ agent: String?, isThere: Bool) {
        own.follow(sessionId: agent, isThere: isThere)
        look()
    }

    private func look() {
        let next = own.look()
        if next != now { now = next }
        for (session, own) in shells where !self.own.keepsTerminals(sessionId: session) {
            own.closeAll()
            shells[session] = nil
        }
        if !next.hasBrowser, let browser {
            browser.close()
            self.browser = nil
        }
    }

    /// Ends what goes on in its views: the chat that they are beside closes.
    func closeAll() {
        change { own in
            for view in now.views { own.closeView(view: view) }
        }
    }

    func setLetters(_ size: UInt8) {
        letters = size
        core.setTerminalLetters(size: size)
    }

    /// Has terminals for `session`, and ends those of sessions that are gone.
    func needShells(
        of session: String, folder: (@MainActor () -> String?)? = nil, isGone: (String) -> Bool
    ) {
        for (id, gone) in shells where id != session && isGone(id) {
            gone.closeAll()
            shells[id] = nil
        }
        if shells[session] == nil { shells[session] = ShellsModel(core: core, session: session, folder: folder) }
    }

    /// Closes the view of these, which have no terminal any more. Where it is open
    /// elsewhere too, it begins with a new one.
    func letGo(of empty: ShellsModel) {
        shells[empty.session] = nil
        change { $0.closeView(view: .terminal) }
    }

    /// Has the side chat of `session`.
    func needSide(of session: String) {
        if side?.session != session { side = SideChatModel(core: core, session: session) }
    }

    /// Has what the agent of `session` remembers.
    func needMemories(of session: String) {
        if memories?.session != session { memories = MemoriesModel(core: core, session: session) }
    }

    /// Has what the folder of `session` has changed.
    func needChanges(of session: String) {
        if changes?.session != session { changes = ChangesModel(core: core, session: session) }
    }

    /// Has the files of `session`.
    func needFiles(of session: String) {
        if files?.session != session { files = FilesModel(core: core, session: session) }
    }

    /// Has the browser.
    func needBrowser() {
        if browser == nil { browser = BrowserModel(core: core) }
    }

    /// Opens a page in the browser.
    func browse(to address: String) {
        needBrowser()
        browser?.go(address)
        open(.browser)
    }

    /// Has what goes on beside the chat of `session`.
    func needTasks(of session: String) {
        if tasks?.session != session { tasks = TasksModel(core: core, session: session) }
    }

    /// They don't show any more, unless others do by now.
    func letGo(of shown: TasksModel?) {
        if tasks === shown { tasks = nil }
    }

    /// Opens the side chat of `session`, with the keyboard in its field.
    func askAside(in session: String) {
        needSide(of: session)
        side?.focus()
        open(.sideChat)
    }

    func open(_ view: WorkspaceView) { change { $0.open(view: view) } }

    /// A click on a view that is open closes it.
    func turn(_ view: WorkspaceView) {
        let isOpen = now.isOpen && now.views.contains(view)
        change { isOpen ? $0.closeView(view: view) : $0.open(view: view) }
    }

    /// Shows the run of `agent`, which the one of `session` started.
    func openRun(of agent: String, in session: String) {
        core.lookAtAgent(sessionId: session, agentId: agent)
        open(.agent)
    }

    /// The run of `agent` as a chat of its own.
    func show(_ agent: String, of session: String) {
        if run?.agent == agent, run?.session == session { return }
        run = Run(session: session, agent: agent, chat: ChatModel(runOf: agent, in: session, core: core))
    }
}

extension WorkspaceView {
    var icon: Glyph {
        switch self {
        case .changes: .fileDiff
        case .browser: .globe
        case .files: .folderOpen
        case .terminal: .terminal
        case .tasks: .listTodo
        case .memories: .layers
        case .sideChat: .messagesSquare
        case .agent: .sparkles
        }
    }

    /// The keys that open it.
    var keys: String? {
        switch self {
        case .changes: "⇧⌘D"
        case .browser: "⇧⌘B"
        case .files: "⇧⌘F"
        case .terminal: "⌃`"
        case .sideChat: "⌘;"
        case .tasks, .memories, .agent: nil
        }
    }

    var name: String { workspaceViewName(view: self) }
}

extension AppModel {
    /// The chat that something can be open beside: the one that shows, or that
    /// of the agent that the user is inside of on Fleet's map.
    var beside: ChatModel? {
        guard showsFleet else { return chat }
        guard let agent = workspace.now.inside, fleetMap?.cockpit?.id == agent else { return nil }
        return fleetMap?.cockpit?.chat
    }

    /// It is open beside that.
    var showsWorkspace: Bool { workspace.now.isOpen && beside != nil }

    /// It has the sidebar's room too.
    var hasWideWorkspace: Bool { showsWorkspace && workspace.now.isWide }

    var showsSidebar: Bool { isSidebarOpen && !hasWideWorkspace }

    /// Whether a field that the keyboard is in is in the workspace.
    func workspaceHolds(_ field: NSTextView?) -> Bool {
        guard showsWorkspace, let field, let whole = field.window?.contentView?.bounds.width else { return false }
        if let pane {
            let middle = field.convert(field.bounds, to: nil).midX
            return middle > pane.frame.minX + pane.frame.width * 0.6 && middle < pane.frame.maxX
        }
        return field.convert(field.bounds, to: nil).midX > whole - workspaceWidth(in: whole)
    }

    /// How wide it is in a window `whole` points wide.
    func workspaceWidth(in whole: CGFloat) -> CGFloat {
        hasWideWorkspace ? (whole - 8) / 2 : panelWidth(in: whole)
    }

    /// The views that the open session has.
    var workspaceViews: [WorkspaceEntry] {
        workspaceViews(hasAgent: false)
    }

    /// The same, for one that `hasAgent` with the view of what its agents do.
    func workspaceViews(hasAgent: Bool) -> [WorkspaceEntry] {
        guard let chat = beside else { return [] }
        let folder = sessions.facts(sessionId: chat.session)?.folder ?? ""
        let server = core.devServer(sessionId: chat.session)
        return workspaceEntries(isStarted: chat.draft == nil, folder: folder, server: server, hasAgent: hasAgent)
    }

    func turnViews(by button: CGRect, below: CGFloat) {
        if case .views = menu { return closeMenu() }
        open(.views(by: button, below: below))
    }

    /// Does what a key means beside a chat. Whether it means anything there.
    func workspaceTakes(_ key: String, _ held: NSEvent.ModifierFlags, isRepeat: Bool) -> Bool {
        guard beside != nil else { return false }
        if held == [.command, .shift], key == "." || key == ">" {
            if !isRepeat { workspace.change { $0.toggle() } }
            return true
        }
        let view: WorkspaceView? =
            switch (held, key) {
            case ([.command, .shift], "d"): .changes
            case ([.command, .shift], "p"), ([.command, .shift], "b"): .browser
            case ([.command, .shift], "f"): .files
            case (.control, "`"): .terminal
            case (.command, ";"): .sideChat
            default: nil
            }
        guard let chat = beside, let view, workspaceViews.contains(where: { $0.view == view }) else { return false }
        if isRepeat { return true }
        if view == .sideChat { workspace.askAside(in: chat.session) } else { workspace.open(view) }
        return true
    }
}

extension DraftModel {
    /// The folder of this computer's that it is to work in.
    var here: String? { state.folder.flatMap { $0.isHere ? $0.path : nil } }
}

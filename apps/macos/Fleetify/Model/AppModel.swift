import AppKit
import FleetifyCore
import Observation
import SwiftUI

/// What the window shows and what the user does in it. What the app knows is
/// the core's; this holds a copy of it, and what is open over it.
@MainActor
@Observable
final class AppModel {
    /// The app in the window, for what has no other way to it. Nobody is in it before
    /// they are signed in.
    private(set) static weak var inWindow: AppModel?

    @ObservationIgnored let core: Core
    /// Signs the user out.
    @ObservationIgnored weak var launch: LaunchModel?
    @ObservationIgnored let sessions: SessionList
    @ObservationIgnored private let navigation: Navigation

    let list = SessionListModel()
    let servers: ServersModel
    /// What is open beside the chats, one at a time.
    @ObservationIgnored private let chats: WorkspaceModel
    /// What is open beside the chat that the user is in: each of several has its
    /// own.
    var workspace: WorkspaceModel { pane?.workspace ?? chats }
    /// What Fleet does for the user's goals.
    let planner: FleetPlannerModel

    /// Where the user is.
    private(set) var here: Whereabouts {
        // The other pages have no panel.
        didSet {
            if here.page != .fleet { isPanelOpen = false }
            followPages()
        }
    }
    /// The page of the plugins, while the user is on it.
    private(set) var plugins: PluginsModel?
    /// The page of the routines, while the user is on it.
    private(set) var routines: RoutinesModel?
    /// The chat of the session that is open, or of one that isn't started yet.
    private(set) var chat: ChatModel?
    /// The MCP servers that failed, or wait for the user to sign in.
    private(set) var troubles: [ServerTrouble] = []
    /// The account's other devices with sessions that the sidebar's search finds.
    private(set) var otherDevices: [OtherDevice] = []
    var foldsOtherDevices: Bool { didSet { core.foldOtherDevices(folds: foldsOtherDevices) } }
    /// The app is the one that the user works in.
    private(set) var isInFront = true
    /// The chats that are side by side, `chat` among them. None while that one has
    /// all of the page.
    private(set) var panes: [PaneModel] = []
    /// Where that is then, in the window.
    @ObservationIgnored var chatFrame = CGRect.zero
    /// Follows that chat's composer, also while the window is closed.
    @ObservationIgnored private var composing: Task<Void, Never>?
    private(set) var activity = FleetActivity(
        agents: 0, isWorking: false, waiting: [], isOnMap: false, hasFleet: true
    )
    private(set) var account: Account
    private(set) var theme: ThemeMode
    /// How the user wants to read the chats.
    private(set) var chatReads: ChatReads
    private(set) var fleetView: FleetView
    private(set) var start = Start.pending
    /// Fleet's map, while it shows.
    var fleetMap: FleetMapModel?

    private(set) var isSidebarOpen = true
    var sidebarWidth: CGFloat = 256
    /// Whether Fleet's panel is open beside its page, and how wide the user made
    /// it.
    private(set) var isPanelOpen = false
    private var wantedPanel: CGFloat?

    /// At most one of these is open, over everything else but a dialog.
    private(set) var menu: Menu?
    /// Which of its pages the menu shows.
    var menuPage = MenuPage.main
    /// Where the menu and the account's row are in the window.
    @ObservationIgnored var menuFrame = CGRect.zero
    @ObservationIgnored var accountRow = CGRect.zero
    /// The dialogs that are open, each over the one before it. The last shows.
    private var dialogs: [Dialog] = []
    /// ssh's question, which is over them all.
    private var question: Dialog?
    var dialog: Dialog? { question ?? dialogs.last }
    /// The settings, while they take the whole window.
    private(set) var settings: SettingsModel?
    /// The library, while it does. The settings may lie over it.
    private(set) var library: LibraryModel?
    /// Where the user signs in to GitHub, over all of it.
    private(set) var gitHub: GitHubModel?
    /// The command palette, over all of it.
    private(set) var palette: PaletteModel?
    /// Where the user writes to the people behind Fleetify, over all of it.
    private(set) var feedback: FeedbackModel?
    /// The pull request that the user writes.
    private(set) var pullForm: PullFormModel?
    /// What an agent says of a branch's changes.
    private(set) var review: ReviewModel?
    /// The details of a session show beside its chat.
    var showsDetails: Bool { didSet { core.showDetails(shows: showsDetails) } }
    /// Those that show, for the window's keys.
    @ObservationIgnored weak var details: DetailsModel?
    /// What `/help` lists.
    private(set) var help: HelpModel?
    /// The saved prompts, to pick one from.
    private(set) var prompts: PromptsModel?
    /// Who can see a session, over all of it.
    private(set) var sharing: ShareModel?
    /// A terminal on a server, over all of it.
    private(set) var terminal: ServerTerminalModel?
    /// The tour of the first launch, over all of it, and where its parts are.
    private(set) var tour: TourModel?
    @ObservationIgnored let spots = TourSpots()
    /// Whether to turn the dashboard sync on, for who was never asked.
    private(set) var syncQuestion: SetUpSyncQuestion?
    /// One of these has the keyboard.
    var isUnderForm: Bool {
        gitHub != nil || palette != nil || feedback != nil || terminal != nil || sharing != nil || pullForm != nil
            || review != nil || help != nil || prompts != nil || tour != nil || syncQuestion != nil
    }
    /// The way from the first set-up into the app, while it takes.
    var wayIn: WayIn?
    /// One of them does: what is under it doesn't hear of the user.
    var isAway: Bool { settings != nil || library != nil }

    /// The rows of the sidebar, and what is done with them by the pointer.
    let rows = RowsModel()

    /// Sessions that are being deleted.
    private(set) var deleting: Set<String> = []

    /// Whether the backend is up.
    enum Start: Equatable {
        case pending, up
        case failed(String)
    }

    init(core: Core) {
        self.core = core
        sessions = core.sessions()
        navigation = core.navigation()
        here = navigation.here()
        account = core.account()
        theme = core.theme()
        chatReads = core.chatReads()
        fleetView = core.fleetView()
        showsDetails = core.showsDetails()
        foldsOtherDevices = core.foldsOtherDevices()
        servers = ServersModel(core: core)
        chats = WorkspaceModel(core: core)
        planner = FleetPlannerModel(core: core)
        servers.asks = { [weak self] in self?.put($0) }
        planner.tells = { [weak self] in self?.tell($0, $1) }
        put(servers.now.question)
        showChat()
        Self.inWindow = self
    }

    // MARK: What the core tells

    /// Follows the core until the task that calls this is cancelled.
    func follow() async {
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.list.follow(self.sessions) }
            group.addTask { await self.followActivity() }
            group.addTask { await self.watchStart() }
            group.addTask { await self.askWhoIsHere() }
            group.addTask { await self.servers.follow() }
            group.addTask { await self.planner.follow() }
            group.addTask { await self.waitForTour() }
            group.addTask { await self.watchFront() }
            group.addTask { await self.followTroubles() }
            group.addTask { await self.followOtherDevices() }
        }
        // The window is closed. The next one waits for the tour anew.
        tour = nil
    }

    /// Knows which MCP servers need the user.
    private func followTroubles() async {
        let updates = core.serverTroubles()
        await withTaskCancellationHandler {
            while let now = await updates.next() { troubles = now }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    /// Knows what goes on on the account's other devices.
    private func followOtherDevices() async {
        let updates = core.otherDevices()
        await withTaskCancellationHandler {
            while let now = await updates.next() { otherDevices = now }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    /// Knows whether the app is the one that the user works in.
    private func watchFront() async {
        let center = NotificationCenter.default
        let names = [NSApplication.didBecomeActiveNotification, NSApplication.didResignActiveNotification]
        let watches = names.map { name in
            center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.isInFront = name == NSApplication.didBecomeActiveNotification }
            }
        }
        // Until the window closes.
        while (try? await Task.sleep(for: .seconds(3600))) != nil {}
        for watch in watches { center.removeObserver(watch) }
    }

    /// Opens the tour of the first launch once the sessions show and nothing lies
    /// over them, unless the user saw it.
    private func waitForTour() async {
        guard tour == nil, core.isTourDue() else { return }
        var wasClear = false
        while (try? await Task.sleep(for: .milliseconds(450))) != nil {
            let isClear = start == .up && list.loaded && wayIn == nil && !isCovered && !isPageCovered
            // The sessions get a moment to show first.
            if isClear, wasClear, openTour() { return }
            wasClear = isClear
        }
    }

    /// Asks about the dashboard sync as the app opens, unless the user was asked.
    func askAboutSync() { syncQuestion = core.syncQuestion() }

    func answerSync(_ isOn: Bool) {
        Task {
            await core.answerSync(isOn: isOn)
            syncQuestion = nil
            dialogClosed()
        }
    }

    /// A dialog is open over the page of the plugins or the routines alone.
    private var isPageCovered: Bool {
        plugins?.form != nil || plugins?.review != nil || routines?.question != nil
    }

    /// False while there is nothing for it to show.
    private func openTour() -> Bool {
        tour = TourModel(spots: spots) { [weak self] isSeen in
            self?.tour = nil
            if isSeen { self?.core.saveTourSeen() }
            self?.dialogClosed()
        }
        guard tour != nil else { return false }
        rows.closeCard()
        composer?.givesKeyboardAway()
        return true
    }

    private func followActivity() async {
        let updates = sessions.subscribeActivity()
        await withTaskCancellationHandler {
            while let now = await updates.next() {
                activity = now
                sessionsChanged()
            }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    private func watchStart() async {
        do {
            try await core.ready()
            // The window may have been closed and opened again.
            guard start != .up else { return }
            start = .up
            core.startPlugins()
            followPages()
        } catch {
            start = .failed(reason(of: error))
        }
    }

    private func askWhoIsHere() async {
        account = await core.currentAccount()
    }

    /// The session that is open may be gone, or have come back.
    func sessionsChanged() {
        lookAround()
        if let card = rows.card, sessions.facts(sessionId: card) == nil {
            rows.closeCard()
        }
    }

    // MARK: Where the user is

    /// A session that isn't started yet stays open, unless this leads elsewhere.
    private func lookAround() {
        let (before, now) = (here, navigation.here())
        if now != before { here = now }
        if now.session != before.session || now.page != before.page || now.panes != before.panes { showChat() }
    }

    /// Goes somewhere, also from a session that isn't started yet.
    private func go(_ way: (Navigation) -> Void) {
        way(navigation)
        here = navigation.here()
        showChat()
    }

    /// The same, among the chats that are side by side.
    func move(_ way: (Navigation) -> Void) { go(way) }

    private func showChat() {
        let wasSplit = !panes.isEmpty
        // The last one of several goes on.
        let left = panes.first { $0.id == here.session }?.chat
        followPanes()
        let isIt = chat?.draft == nil && chat?.session == here.session
        if isIt, wasSplit == !panes.isEmpty, pane == nil || pane?.chat === chat { return }
        enter(
            here.session.map { session in
                // One that was among others, or is now, goes on.
                pane?.chat ?? left ?? (isIt ? chat : nil) ?? ChatModel(core: core, session: session)
            }
        )
    }

    /// Has a model for each of the chats that are side by side.
    private func followPanes() {
        let sessions = here.panes.sessions
        guard sessions != panes.map(\.id) else { return }
        // On another page they wait.
        if here.session == nil { return }
        let next = sessions.map { session in
            if let had = panes.first(where: { $0.id == session }) { return had }
            let alone = panes.isEmpty && chat?.draft == nil && chat?.session == session ? chat : nil
            if alone != nil { composing?.cancel() }
            let pane = PaneModel(chat: alone ?? ChatModel(core: core, session: session), core: core)
            prepare(pane.chat.composer) { [weak chat = pane.chat] in chat?.scroll.goToEnd() }
            return pane
        }
        let gone = panes.filter { pane in !next.contains { $0 === pane } }
        panes = next
        for pane in gone { pane.close() }
    }

    private func enter(_ next: ChatModel?) {
        // One that stays open would take what is typed into the next chat.
        closeMenu()
        keepName()
        chat?.composer.stopListening()
        let draft = chat?.draft
        chat = next
        draft?.leave()
        if let chat { prepare(chat.composer) { [weak chat] in chat?.scroll.goToEnd() } }
        // Of several that appear at once only this one has the keyboard.
        for pane in panes { pane.chat.composer.startsFocused = false }
        chat?.composer.startsFocused = true
        composing?.cancel()
        // Each of several is followed as it is.
        composing = pane != nil ? nil : (chat?.composer).map { composer in Task { await composer.follow() } }
    }

    /// Does for a composer what that can't do itself. `sent` is for its page.
    func prepare(_ composer: ComposerModel, sent: @escaping () -> Void = {}) {
        composer.tells = { [weak self, weak composer] effect in
            switch effect {
            case .sent: sent()
            case .heard: composer?.focus()
            case .newSession: self?.newSession()
            case .openRunPanel: composer?.show(.run)
            case .openHelp(let help): self?.open(help)
            case .openPrompts: if let composer { self?.openPrompts(for: composer) }
            }
        }
        composer.leadsToBypass = { [weak self] in self?.openSettings(pointsAtBypass: true) }
        composer.isUnderDialog = { [weak self] in
            self?.dialog != nil || self?.isUnderForm == true || self?.isAway == true
        }
    }

    func show(_ page: Page) {
        go { $0.show(page: page) }
    }

    func open(_ sessionId: String) {
        go { $0.open(sessionId: sessionId) }
    }

    func goBack() {
        go { $0.back() }
    }

    func goForward() {
        go { $0.forward() }
    }

    private func leave(_ sessionId: String) {
        navigation.leave(sessionId: sessionId)
        lookAround()
    }

    /// Shows Fleet, as its map or as its chat.
    func showFleet(_ view: FleetView) {
        if view != fleetView {
            core.setFleetView(view: view)
            fleetView = view
        }
        show(.fleet)
    }

    /// The page is Fleet's.
    var showsFleet: Bool {
        start == .up && chat == nil && here.page == .fleet && activity.hasFleet && list.loaded
    }

    /// What Fleet's page has under its header.
    enum FleetKind {
        case map
        /// What is there instead of the map before there is an agent.
        case empty
        /// Fleet's own chat.
        case talk
    }

    var fleetKind: FleetKind {
        if fleetView == .chat { return .talk }
        if activity.isOnMap { return .map }
        return fleetMap?.talk.isSilent == false ? .talk : .empty
    }

    /// The page is Fleet's map itself, also behind what the user is inside of.
    var showsMap: Bool { showsFleet && fleetKind == .map }

    /// The same, with nothing in front of it.
    var isOnMap: Bool { showsMap && fleetMap?.front.isDived != true }

    /// Where the user writes: in a chat, or on Fleet's page.
    var composer: ComposerModel? { chat?.composer ?? (showsFleet ? fleetMap?.composer : nil) }

    /// The conversation that shows, on a page of its own or on Fleet's.
    var shownChat: ChatModel? { chat ?? (showsFleet ? fleetMap?.shownChat : nil) }

    // MARK: How it looks

    /// How large the letters of all terminals are.
    func setLetters(_ size: UInt8) {
        for workspace in [chats] + panes.map(\.workspace) { workspace.setLetters(size) }
    }

    func setTheme(_ mode: ThemeMode) {
        core.setTheme(mode: mode)
        theme = mode
        launch?.show(theme: mode)
    }

    func read(as reads: ChatReads) {
        core.setChatReads(reads: reads)
        chatReads = reads
    }

    // MARK: What opens over the window

    /// Hides the sidebar, and what belongs to it, or shows it.
    func toggleSidebar() {
        isSidebarOpen.toggle()
        // A row that is gone doesn't say that the pointer left it.
        rows.closeCard()
        closeMenu()
    }

    func togglePanel() { isPanelOpen.toggle() }

    /// It stands beside the page. Inside of an agent it doesn't, and is back
    /// afterwards.
    var showsPanel: Bool { isPanelOpen && showsFleet && fleetMap?.isInAgent != true }

    /// How wide it is in a window `whole` points wide, whose page keeps some room
    /// too.
    func panelWidth(in whole: CGFloat) -> CGFloat { panel(as: wantedPanel, in: whole) }

    func widenPanel(to width: CGFloat, in whole: CGFloat) { wantedPanel = panel(as: width, in: whole) }

    /// The pages of the plugins and the routines are there as long as the user is
    /// on them.
    private func followPages() {
        let page = here.session == nil && start == .up ? here.page : nil
        // Whoever goes elsewhere is inside of no agent on Fleet's map any more.
        if here.session != nil || page != .fleet { workspace.follow(nil, isThere: false) }
        // The pages of these have nothing beside them.
        if page == .plugins || page == .routines { workspace.change { $0.close() } }
        if (page == .plugins) != (plugins != nil) {
            plugins?.left()
            plugins = page == .plugins ? PluginsModel(core: core) { [weak self] in self?.tell($0, $1) } : nil
        }
        if (page == .routines) != (routines != nil) {
            routines = page == .routines ? RoutinesModel(core: core) : nil
        }
    }

    private func panel(as wanted: CGFloat?, in whole: CGFloat) -> CGFloat {
        fleetPanelWidth(
            wanted: wanted.map { Double($0) }, whole: whole, sidebar: isSidebarOpen ? sidebarWidth : 0
        )
    }

    /// Something is open over the page and the sidebar.
    var isCovered: Bool { menu != nil || dialog != nil || isUnderForm || isAway }

    func open(_ menu: Menu) {
        rows.closeCard()
        menuPage = .main
        menuFrame = .zero
        self.menu = menu
    }

    /// Opens the menu of the session whose chat is open, below its name.
    func openChatMenu(at point: CGPoint) {
        guard chat?.draft == nil else { return open(.draft(at: point)) }
        guard let id = chat?.session, let facts = sessions.facts(sessionId: id) else { return }
        open(.session(SessionMenuOf(facts, row: list.row(id)), at: point))
    }

    func closeMenu() {
        menu = nil
    }

    func ask(_ dialog: Dialog) {
        rows.closeCard()
        menu = nil
        dialogs.append(dialog)
    }

    /// Puts a question of ssh's to the user in place of the one before, which
    /// was answered, or which ssh no longer waits for.
    private func put(_ next: ServerQuestion?) {
        let isOver = question != nil && next == nil
        question = next.map { asked in
            Dialog(asked) { [servers] in servers.answer(asked.id, $0) }
        }
        if next != nil {
            rows.closeCard()
            menu = nil
        }
        if isOver { dialogClosed() }
    }

    /// Closes the dialog and does what it asked about.
    func agree() {
        if let dialog, dialog.namesFile, let problem = fileNameProblem(name: dialog.typed) {
            dialog.problem = problem
            return
        }
        guard let dialog = takeDialog() else { return }
        let typed = dialog.typed
        dialog.answer(dialog.namesFile ? typed.trimmingCharacters(in: .whitespacesAndNewlines) : typed)
        dialogClosed()
    }

    func cancelDialog() {
        guard let dialog = takeDialog() else { return }
        dialog.ssh?.cancelled()
        dialogClosed()
    }

    private func takeDialog() -> Dialog? {
        guard let question else { return dialogs.popLast() }
        self.question = nil
        return question
    }

    /// The keyboard goes back to the page, once the dialog is gone from it.
    private func dialogClosed() {
        Task { composer?.dialogClosed() }
    }

    func tell(_ title: String, _ message: String) {
        ask(Dialog(title: title, message: message, agree: "OK", isNotice: true))
    }

    /// Says that a part of the app comes later.
    func notHereYet(_ what: String) {
        tell("\(what) isn't here yet", "This part of Fleetify hasn't moved to the native app so far.")
    }

    // MARK: The settings

    /// Opens the settings over the window, or another page of theirs. What is
    /// under them stays as it is.
    func openSettings(_ tab: SettingsTab = .general, pointsAtBypass: Bool = false) {
        // Until then nobody answers most of what they ask. Of a start that failed
        // they have the logs.
        guard start != .pending else { return }
        closeMenu()
        if let settings { return settings.show(tab) }
        leavePage()
        settings = SettingsModel(core: core, servers: servers, tab: tab, pointsAtBypass: pointsAtBypass)
    }

    func closeSettings() {
        closeMenu()
        guard settings != nil else { return }
        settings = nil
        // Dictation may have been set up.
        composer?.act { $0.lookAtVoice() }
    }

    /// Closes what is open on the page as something comes over all of it.
    private func leavePage() {
        rows.closeCard()
        keepName()
        composer?.close()
        composer?.givesKeyboardAway()
        // The settings have some of the same, which may be changed there meanwhile.
        fleetMap?.dock.leave()
    }

    /// Leaves what takes the whole window for a page.
    func leave(for page: Page) {
        comeBack()
        show(page)
    }

    /// Closes what takes the whole window.
    private func comeBack() {
        closeSettings()
        closeLibrary()
    }

    // MARK: GitHub

    /// Has the user sign in to GitHub. The MCP `server` that uses that is looked
    /// at once they are done.
    func connectGitHub(for server: String? = nil) {
        guard gitHub == nil else { return }
        closeMenu()
        composer?.givesKeyboardAway()
        gitHub = GitHubModel(core: core) { [weak self] in
            guard let gitHub = self?.gitHub else { return }
            self?.gitHub = nil
            if let server { gitHub.core.lookAt(server: server) }
            // What the account may see can have changed without the choice of it.
            self?.chat?.draft?.act { $0.lookAt(tab: $0.look().tab) }
            self?.dialogClosed()
        }
    }

    // MARK: The palette, and feedback

    /// Opens the palette, or closes it.
    func turnPalette() {
        if palette != nil { return closePalette() }
        guard start != .pending, !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer?.givesKeyboardAway()
        palette = PaletteModel(core: core) { [weak self] in self?.run($0) }
    }

    func closePalette() {
        guard palette != nil else { return }
        palette = nil
        dialogClosed()
    }

    /// Does what was picked in the palette. What leads somewhere leaves the
    /// settings and the library first.
    private func run(_ does: PaletteDoes) {
        let palette = palette
        closePalette()
        switch does {
        // The palette asks for it itself.
        case .task: break
        case .open(let id):
            comeBack()
            open(id)
        case .stop(let ids): for id in ids { sessions.stop(sessionId: id) }
        case .go(let page): leave(for: page)
        case .library:
            closeSettings()
            openLibrary()
        case .settings: openSettings()
        case .new:
            comeBack()
            newSession()
        case .fleet(let asMap):
            comeBack()
            showFleet(asMap ? .map : .chat)
        case .sidebar:
            comeBack()
            toggleSidebar()
        case .theme:
            let next: ThemeMode =
                switch theme {
                case .system: .light
                case .light: .dark
                case .dark: .system
                }
            setTheme(next)
        case .auto(let isOn):
            palette?.core.setAuto(isOn: isOn)
            // Fleet's composer shows it.
            fleetMap?.talk.composer.act { $0.setFleetMode(mode: isOn ? .auto : .manual) }
        }
    }

    /// Opens the dialog that sends feedback.
    func giveFeedback() {
        guard !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer?.givesKeyboardAway()
        feedback = FeedbackModel(core: core, tell: { [weak self] in self?.tell($0, $1) }) { [weak self] in
            self?.feedback = nil
            self?.dialogClosed()
        }
    }

    /// Opens the dialog in which the user writes a pull request.
    func open(_ form: PullForm, isDraft: Bool) {
        closeMenu()
        rows.closeCard()
        pullForm = PullFormModel(core: form, isDraft: isDraft, tell: { [weak self] in self?.tell($0, $1) }) {
            [weak self] in
            self?.pullForm = nil
            self?.dialogClosed()
        }
    }

    /// Has `agent` review what a session's branch changes.
    func open(_ form: ReviewForm, by agent: String) {
        closeMenu()
        rows.closeCard()
        review = ReviewModel(core: form, asked: agent) { [weak self] in
            self?.review = nil
            self?.dialogClosed()
        }
    }

    func open(_ help: Help) {
        guard !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer?.givesKeyboardAway()
        self.help = HelpModel(help: help) { [weak self] in
            self?.help = nil
            self?.dialogClosed()
        }
    }

    /// Has the user pick a saved prompt, which goes out from `composer`.
    private func openPrompts(for composer: ComposerModel) {
        guard !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer.givesKeyboardAway()
        prompts = PromptsModel(composer: composer) { [weak self] in
            self?.prompts = nil
            self?.dialogClosed()
        }
    }

    /// Shows who can see a session, and copies of it.
    func share(_ session: String) {
        guard !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer?.givesKeyboardAway()
        sharing = ShareModel(core: core, session: session) { [weak self] why in
            self?.tell("Couldn't copy the session", why)
        } closed: { [weak self] in
            self?.sharing = nil
            self?.dialogClosed()
        }
    }

    /// Opens a terminal on the server `id`, which the user calls `name`.
    /// `ended` hears of the code that its program ended with.
    func openTerminal(
        on id: String, name: String, for job: TerminalJob, ended: @escaping @MainActor (Int64?) -> Void = { _ in }
    ) {
        guard !isUnderForm else { return }
        closeMenu()
        rows.closeCard()
        composer?.givesKeyboardAway()
        terminal = ServerTerminalModel(core: core, id: id, name: name, job: job, ended: ended) { [weak self] in
            self?.terminal = nil
            self?.dialogClosed()
        }
    }

    // MARK: The library

    func openLibrary() {
        guard start != .pending, library == nil else { return }
        closeMenu()
        leavePage()
        library = LibraryModel(core: core) { [weak self] in self?.tell($0, $1) }
    }

    func closeLibrary() {
        guard library != nil else { return }
        closeMenu()
        library = nil
    }

    /// The field whose agents are open went somewhere else.
    func agentsMoved(to field: CGRect) {
        if case .agents = menu { menu = .agents(by: field) }
    }

    // MARK: What is done with sessions

    /// Opens a session that starts with its first message.
    func newSession() {
        open(core.newSession())
    }

    /// Opens one that works in what comes from `source`, and lets the user pick
    /// that.
    func newSession(from source: DraftSource) {
        newSession()
        guard let draft = chat?.draft else { return }
        draft.act { $0.lookAt(tab: source) }
        draft.show(.source)
    }

    /// Moves a session to the place that was picked, once the user agrees.
    func askToMove(_ place: SessionDraft, _ question: MoveQuestion) {
        ask(Dialog(title: question.title, message: question.message, agree: question.confirm) { [weak self] _ in
            Task {
                if let why = await place.moveSession() { self?.tell("Couldn't move the session", why) }
            }
        })
    }

    private func open(_ draft: SessionDraft) {
        navigation.leavePanes()
        navigation.show(page: .fleet)
        here = navigation.here()
        for pane in panes { pane.close() }
        panes = []
        let before = chat?.draft == nil ? nil : chat?.composer.core
        let next = ChatModel(draft: draft)
        enter(next)
        // What was written for one goes along to the next.
        if let before { next.composer.act { $0.takeOver(before: before) } }
        guard let model = next.draft else { return }
        model.ended = { [weak self, weak model] start in
            if let model { self?.ended(start, of: model) }
        }
        // This goes on until its start is done, whatever shows meanwhile.
        Task { await model.follow() }
    }

    /// A session was started, or couldn't be. The user may be elsewhere by now.
    private func ended(_ start: DraftStart, of draft: DraftModel) {
        let isOpen = chat?.draft === draft
        switch start {
        case .started(let id):
            if isOpen { open(id) }
        case .failed(let why):
            if isOpen {
                draft.takeBack()
            } else {
                ask(
                    Dialog(title: "Couldn't start the session", message: why, agree: "Open it again") {
                        [weak self] _ in
                        guard let self else { return }
                        comeBack()
                        open(core.reopen(draft: draft.core))
                    }
                )
            }
        case .no, .underway: break
        }
    }

    /// Makes a copy of the session, and opens it.
    func fork(_ id: String) {
        Task {
            guard let copy = await sessions.fork(sessionId: id) else { return }
            open(copy)
        }
    }

    func archive(_ id: String) {
        sessions.archive(sessionId: id)
        leave(id)
    }

    /// Opens the chat of a session in Fleet's panel. Fleet's own has a page that
    /// the others don't.
    func openChat(_ id: String) {
        if fleetMap?.panel?.isFleets(id) == true { showFleet(.chat) } else { open(id) }
    }

    /// Stops these sessions once the user agrees.
    func stopAll(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        ask(
            Dialog(title: asksToStopSessions(count: UInt32(ids.count)), agree: "OK") { [sessions] _ in
                for id in ids { sessions.stop(sessionId: id) }
            }
        )
    }

    /// Stops all agents that work on this computer, but for Fleet's own. At once.
    func stopEverything() { sessions.stopEverything() }

    /// Archives these, which nobody touched for a day, once the user agrees.
    func archiveIdle(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        ask(
            Dialog(title: asksToArchiveSessions(count: UInt32(ids.count)), agree: "OK") { [weak self] _ in
                for id in ids { self?.archive(id) }
            }
        )
    }

    func archiveAll() {
        for id in list.listed { archive(id) }
    }

    /// Closes the menu and does what was picked in it.
    func act(_ action: SessionAction, on session: SessionMenuOf) {
        closeMenu()
        let id = session.id
        // It may be gone since the menu opened.
        guard let facts = sessions.facts(sessionId: id) else { return }
        switch action {
        // What the row said, whatever changed since.
        case .pin: sessions.pin(sessionId: id, pinned: !session.pinned)
        // Another chat may have opened behind the menu.
        case .rename where session.isInChat && chat?.session == id: startRenaming()
        case .rename: rename(id)
        case .sendFeedback: giveFeedback()
        case .clear: if let chat, chat.session == id { chat.core.clear() }
        case .openChat: openChat(id)
        case .fork: fork(id)
        case .foldNest: sessions.foldNest(sessionId: id, folded: !session.nestFolded)
        case .export(let format): export(id, as: format)
        case .stop: sessions.stop(sessionId: id)
        case .restart: sessions.restart(sessionId: id)
        case .reset: reset(id)
        case .archive: archive(id)
        case .delete: delete(id)
        case .showFolder:
            if let folder = facts.folder { core.openFolder(folder: folder) }
        case .openIn(let editor):
            if let folder = facts.folder { core.openInEditor(editorId: editor, folder: folder) }
        }
    }

    /// What the session of a chat is called.
    func name(of chat: ChatModel) -> String {
        let title = chat.draft?.state.title ?? sessions.facts(sessionId: chat.session)?.title ?? ""
        return title.isEmpty ? "Untitled session" : title
    }

    /// Has the name of the open chat's session typed in its place.
    func startRenaming() {
        if let chat, !chat.isRenaming { chat.newName = name(of: chat) }
    }

    /// Gives the session of the open chat the name that was typed, if one was.
    func keepName() {
        guard let chat, let typed = chat.newName else { return }
        chat.newName = nil
        let new = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !new.isEmpty, new != name(of: chat) else { return }
        if let draft = chat.draft { return draft.act { $0.rename(title: new) } }
        // It may be gone by now.
        guard sessions.facts(sessionId: chat.session) != nil else { return }
        sessions.rename(sessionId: chat.session, title: new)
    }

    /// Asks for the session's new name.
    func rename(_ id: String) {
        guard let facts = sessions.facts(sessionId: id) else { return }
        ask(
            Dialog(title: "Rename:", agree: "OK", field: facts.title) { [sessions] name in
                if !name.isEmpty { sessions.rename(sessionId: id, title: name) }
            }
        )
    }

    /// Has the agent start over with its next message, once the user agrees.
    func reset(_ id: String) {
        guard let facts = sessions.facts(sessionId: id) else { return }
        ask(
            Dialog(
                title: "Reset \"\(facts.title)\"?",
                message: """
                    This wipes the Claude conversation cursor and starts the next message in a \
                    brand-new Claude session. Your chat history here is preserved — only the upstream \
                    resume id is dropped. Use this if the agent is stuck on "No conversation found".
                    """,
                agree: "OK"
            ) { [sessions] _ in
                sessions.reset(sessionId: id)
            }
        )
    }

    /// Asks where to, and saves all that was said there.
    func export(_ id: String, as format: ExportFormat) {
        guard let place = core.exportPlace(sessionId: id, format: format) else { return }
        let panel = NSSavePanel()
        panel.directoryURL = URL(fileURLWithPath: place.folder, isDirectory: true)
        panel.nameFieldStringValue = place.name
        panel.begin { [self] answer in
            guard answer == .OK, let file = panel.url else { return }
            save(id, as: format, to: file.path(percentEncoded: false))
        }
    }

    func save(_ id: String, as format: ExportFormat, to path: String) {
        Task {
            let failed = await core.exportSession(sessionId: id, format: format, path: path)
            if let failed { tell("Couldn't export the session", failed) }
        }
    }

    /// Deletes the session once the user agrees.
    func delete(_ id: String) {
        guard let facts = sessions.facts(sessionId: id) else { return }
        let message =
            switch facts.deletion {
            case .worktree:
                """
                This permanently removes the session, its messages and its worktree. Uncommitted \
                changes in the worktree are kept in a git stash first; ignored files and nested \
                repositories in it are not. If the stash can't be made, nothing is deleted. This can't \
                be undone.
                """
            case .keepsWorktree:
                """
                This permanently removes the session and its messages. Its worktree is kept: a \
                terminal may be using it. This can't be undone.
                """
            case .session:
                "This permanently removes the session and its messages. This can't be undone."
            }
        ask(
            Dialog(title: "Delete \"\(facts.title)\"?", message: message, agree: "Delete", isDestructive: true) {
                [weak self] _ in self?.deleteNow(facts)
            }
        )
    }

    private func deleteNow(_ facts: SessionFacts) {
        guard deleting.insert(facts.id).inserted else { return }
        Task {
            let removal = await sessions.delete(sessionId: facts.id)
            deleting.remove(facts.id)
            tell(removal, of: facts)
        }
    }

    private func tell(_ removal: SessionRemoval?, of facts: SessionFacts) {
        switch removal {
        case .removed, nil:
            leave(facts.id)
        case .stashed(let stash, let message):
            leave(facts.id)
            tell(
                "Uncommitted work kept in a git stash",
                """
                What "\(facts.title)" left uncommitted is in a git stash in \(facts.projectPath). There, \
                `git stash list` shows it as "\(message)". Restore it with `git stash apply \(stash)`.
                """
            )
        case .kept(let why):
            open(facts.id)
            tell(
                "Nothing was deleted",
                """
                "\(facts.title)" wasn't deleted: what it left uncommitted in its worktree couldn't be \
                saved in a git stash (\(why)). The session and its worktree are as they were.
                """
            )
        }
    }

    /// Deletes every session in the list once the user agrees.
    func deleteAll() {
        // Those the user is asked about, not those that come in the meantime.
        let listed = list.listed
        ask(
            Dialog(
                title: "Delete all \(listed.count) sessions?",
                message: """
                    This permanently removes every session in the list and its messages. Worktrees \
                    Fleetify made are removed too; what they left uncommitted is not saved. This can't \
                    be undone.
                    """,
                agree: "Delete all",
                isDestructive: true
            ) { [weak self] _ in
                guard let self else { return }
                sessions.deleteAll(sessionIds: listed)
                for id in listed { leave(id) }
            }
        )
    }
}

/// What opens at a place in the window until something is picked.
enum Menu: Equatable {
    /// What can be done with one session, at a point of the window.
    case session(SessionMenuOf, at: CGPoint)
    /// What can be done with the open session that isn't started yet.
    case draft(at: CGPoint)
    /// How the list is set up, and what is done to all of it.
    case list(at: CGPoint)
    /// What can be done with the text that is selected in the chat.
    case selection(String, at: CGPoint)
    /// Who is signed in, and the way to the settings.
    case account
    /// What can be done with something the account is signed in on, by the
    /// button that is here.
    case device(AccountModel.Which, by: CGRect)
    /// One of several values, by the field that is here.
    case choices(OpenChoices, by: CGRect)
    /// The models that new sessions can start with, by the button that is here,
    /// in this card.
    case models(by: CGRect, of: CGRect)
    /// What can be done with the server that has this ID, by the button that is
    /// here.
    case server(String, by: CGRect)
    /// What can be done about the server with this ID, which the open session
    /// runs on, by the button that is here.
    case serverOf(String, by: CGRect)
    /// The views that can be opened beside a chat, by the button that is here and
    /// so far under it.
    case views(by: CGRect, below: CGFloat)
    /// What can be done with the terminals beside the chat, by the button that is
    /// here.
    case terminal(by: CGRect)
    /// What can be done with the changes beside the chat, by the button that is
    /// here.
    case changes(ChangesMenu.Which, by: CGRect)
    /// What a row of the open session's details has more of, by the button that
    /// is here.
    case details([DetailButton], by: CGRect)
    /// What can be done with the files beside the chat, by the button that is
    /// here.
    case files(by: CGRect)
    /// What can be done with a row of their tree, or with the folder itself.
    case treeRow(TreeRow?, at: CGPoint)
    /// What the browser beside the chat knows, and what can be done with its
    /// page, by the button that is here, in this bar.
    case browser(BrowserMenu.Which, by: CGRect, of: CGRect)
    /// What can be done with the MCP server that has this name, by the button
    /// that is here.
    case tool(String, by: CGRect)
    /// What can be done with the session whose card on Fleet's map is there.
    case card(String, at: CardMenuPlace)
    /// What is rarely done with the agent that the user is inside of, by the
    /// button that is here.
    case agent(String, by: CGRect)
    /// What can be done with an item of the library, by the button that is here.
    case item(LibraryRow, by: CGRect)
    /// The agents that one can be for, by the field that is here.
    case agents(by: CGRect)
    /// What can be done with the routine that has this ID, by the button that is
    /// here.
    case routine(String, by: CGRect)
    /// What the agent of a routine may do without asking, and its models, each by
    /// the button that is here.
    case routineModes(by: CGRect)
    case routineModels(by: CGRect)

    /// Where the button is that opened it, which closes it itself.
    var button: CGRect? {
        switch self {
        case .device(_, let button), .choices(_, let button), .models(let button, _), .server(_, let button),
            .serverOf(_, let button), .views(let button, _), .terminal(let button),
            .changes(_, let button), .details(_, let button), .files(let button), .browser(_, let button, _),
            .tool(_, let button), .agent(_, let button), .item(_, let button), .agents(let button),
            .routine(_, let button), .routineModes(let button), .routineModels(let button):
            button
        case .card(_, .over(let button)): button
        case .session, .draft, .list, .selection, .account, .card, .treeRow: nil
        }
    }
}

/// Where the menu of a card opens.
enum CardMenuPlace: Equatable {
    /// With its corner where the pointer is.
    case at(CGPoint)
    /// Over the button that opened it.
    case over(CGRect)
}

/// A form that is open over the settings, or over the library.
@MainActor
protocol PageForm: AnyObject {
    /// Closes it, unless what it does goes on.
    func close()
}

extension AppModel {
    /// The form that is over the others, if one is open.
    var pageForm: (any PageForm)? {
        // Of what is under the settings none shows.
        let overAll: [(any PageForm)?] = [terminal, sharing, feedback, pullForm, review, help, prompts, gitHub]
        if let form = overAll.compactMap({ $0 }).first { return form }
        return remote?.form ?? tools?.bundle ?? tools?.form ?? (settings == nil ? library?.form : nil)
    }
}

/// A page of a menu, which turns to it in place.
enum MenuPage {
    case main, openIn, export, groupBy, sortBy, appearance
    /// How large a terminal's letters are.
    case letters
    /// Those of the files.
    case treePlace, tabs, moreFiles
    /// Those of the browser.
    case viewport, moreBrowser
}

/// What a session's menu does.
enum SessionAction: Equatable {
    case pin, rename, fork, foldNest, stop, restart, reset, archive, delete
    case export(ExportFormat)
    /// Only from Fleet's panel.
    case openChat
    /// Only from the session's own chat.
    case sendFeedback, clear
    /// Shows its folder in Finder.
    case showFolder
    case openIn(editor: String)
}

/// The session a menu is of, as its row was when it opened.
struct SessionMenuOf: Equatable {
    let id: String
    let pinned: Bool
    /// How many the list nests below it, and whether they are folded away.
    let nest: Int
    let nestFolded: Bool
    /// Where it is open.
    let place: Place

    enum Place: Equatable {
        case list
        /// The header of the session's chat.
        case chat
        /// Fleet's panel, which leaves out what the session has on the map.
        case panel(isFleets: Bool)
    }

    var isInChat: Bool { place == .chat }
    /// Fleet's own session is known by its name.
    var canRename: Bool { place != .panel(isFleets: true) }

    init(_ row: SessionRow) {
        id = row.id
        pinned = row.pinned
        nest = row.nest
        nestFolded = row.nestFolded
        place = .list
    }

    /// The menu in Fleet's panel.
    init(_ facts: SessionFacts, isFleets: Bool) {
        id = facts.id
        pinned = facts.pinned
        nest = 0
        nestFolded = false
        place = .panel(isFleets: isFleets)
    }

    /// The menu in the header of the session's chat. The list may not show it.
    init(_ facts: SessionFacts, row: SessionRow?) {
        id = facts.id
        pinned = facts.pinned
        nest = row?.nest ?? 0
        nestFolded = row?.nestFolded ?? false
        place = .chat
    }
}

/// A question over the window, or something it tells.
@MainActor
@Observable
final class Dialog {
    let title: String
    let message: String?
    /// The button that agrees.
    let agree: String
    let cancel: String
    let isDestructive: Bool
    /// What the user is warned of before they agree. It is red then, and the
    /// keyboard is on the button that cancels.
    let warnings: [String]
    /// Nothing is asked: it can only be closed.
    let isNotice: Bool
    let hasField: Bool
    /// How much of what is in the field is selected, or all of it.
    let selected: String?
    /// The field has the name of a file or a folder.
    let namesFile: Bool
    /// Why the name that the user tried won't do.
    var problem: String?
    /// ssh asks it. A press beside it doesn't cancel then.
    let ssh: Ssh?
    /// What the keyboard is on. The button that cancels then takes Return.
    var focus: Part?
    /// What its field holds.
    var typed: String { didSet { problem = nil } }
    @ObservationIgnored let answer: (String) -> Void

    init(
        title: String,
        message: String? = nil,
        agree: String,
        cancel: String = "Cancel",
        isDestructive: Bool = false,
        warnings: [String] = [],
        isNotice: Bool = false,
        field: String? = nil,
        selected: String? = nil,
        namesFile: Bool = false,
        ssh: Ssh? = nil,
        answer: @escaping (String) -> Void = { _ in }
    ) {
        self.title = title
        self.message = message
        self.agree = agree
        self.cancel = cancel
        self.isDestructive = isDestructive
        self.warnings = warnings
        self.isNotice = isNotice
        hasField = field != nil
        typed = field ?? ""
        self.selected = selected
        self.namesFile = namesFile
        self.ssh = ssh
        self.answer = answer
        focus = firstFocus
    }

    enum Part {
        case field, cancel, agree
    }

    /// What a question of ssh's has besides.
    struct Ssh {
        /// Dots show for what is typed.
        var isSecret = false
        /// What the server's key is known by, and what that is called.
        var key: String?
        var keyName: String?
        var note: String?
        /// ssh waits for this answer too.
        let cancelled: () -> Void
    }

    /// What the keyboard is on as it opens. Trusting a server takes more than
    /// Return.
    var firstFocus: Part { hasField ? .field : warnings.isEmpty && ssh == nil ? .agree : .cancel }

    /// Moves the keyboard to the next of its parts, or `back` to the one before.
    func turnFocus(back: Bool) {
        let parts: [Part] = (hasField ? [.field] : []) + (isNotice ? [.agree] : [.cancel, .agree])
        let now = focus.flatMap(parts.firstIndex)
        let next = now.map { $0 + (back ? parts.count - 1 : 1) } ?? 0
        focus = parts[next % parts.count]
    }
}

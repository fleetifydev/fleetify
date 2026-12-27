import AppKit
import FleetifyCore
import Observation

/// The first set-up (`onboarding/onboarding-chat.tsx`), a chat that asks the user
/// what to use and how. The core writes it; this holds a copy of it, and what the
/// user does in it.
@MainActor
@Observable
final class SetUpModel {
    private(set) var chat: SetUpChat
    /// Those that the user picked, once they did.
    private(set) var rows: [SetUpRowModel] = []
    /// The IDs of those that are ticked, before that.
    private(set) var ticked: Set<String> = []
    /// The one whose models the user picks from.
    private(set) var first: First?
    /// The user stopped to wait for GitHub's CLI.
    private(set) var isStopped = false
    /// The user is through, and it goes.
    private(set) var isLeaving = false

    struct First {
        let agent: SetUpAgent
        let models: [SetUpAgentModel]
    }

    /// Lends it the theme, and the lists that open over it.
    @ObservationIgnored let app: AppModel
    @ObservationIgnored let core: FirstSetUp
    @ObservationIgnored let scroll = PageScroll()

    init(core: FirstSetUp, app: AppModel) {
        self.core = core
        self.app = app
        chat = core.now()
        // For as long as it is there, also while the window is closed.
        Task { [weak self] in
            repeat { self?.catchUp() } while await core.next()
        }
    }

    /// Ends it: the user goes on into the app, or is signed out.
    func end() { core.close() }

    private func catchUp() {
        let now = core.now()
        guard now != chat else { return }
        let hasMore = now.messages != chat.messages
        chat = now
        if rows.map(\.id) == now.rows.map(\.id) {
            for (model, row) in zip(rows, now.rows) { model.take(row, isPast: now.isChecked) }
        } else {
            rows = now.rows.map { SetUpRowModel(app: app, core: core, row: $0) }
        }
        if hasMore { scroll.goToEnd() }
    }

    // MARK: The answers

    func turn(_ id: String) {
        if ticked.remove(id) == nil { ticked.insert(id) }
    }

    func tickInstalled() {
        for offer in chat.offers where offer.section == .installed { ticked.insert(offer.id) }
    }

    func pick() { core.pick(ids: Array(ticked)) }

    /// Takes the only model there is, or has the user pick one of them.
    func choose(_ agent: SetUpAgent) {
        let models = core.models(of: agent.id)
        if models.count > 1 {
            first = First(agent: agent, models: models)
        } else {
            core.pickFirst(of: agent.id, model: models.first?.id)
        }
    }

    func chooseAnother() { first = nil }

    func connect(by method: GitHubMethod) {
        isStopped = false
        core.connectGitHub(by: method)
    }

    func stopWaiting() {
        isStopped = true
        core.stopConnectingGitHub()
    }

    /// Goes on into the app. True the first time.
    func finish() -> Bool {
        guard chat.isDone, !isLeaving else { return false }
        isLeaving = true
        core.finish()
        return true
    }

    // MARK: The keyboard

    func takes(key event: NSEvent) -> Bool {
        let held = event.modifierFlags.intersection([.command, .control, .option, .shift])
        guard held.isEmpty else { return false }
        if app.menu != nil { return app.takes(key: event) }
        guard event.keyCode == 53, let row = rows.first(where: { $0.entry?.hasKeyboard == true }) else { return false }
        if (event.window?.firstResponder as? NSTextView)?.hasMarkedText() == true { return false }
        row.close()
        return true
    }
}

/// How one stands that the user picked, and what they do about it.
@MainActor
@Observable
final class SetUpRowModel: Identifiable {
    private(set) var row: SetUpRow
    /// The user went on from here.
    private(set) var isPast = false
    /// Its key or address, while the user writes one.
    private(set) var entry: Entry?
    /// The saved key as it may be shown.
    private(set) var preview: String?
    private(set) var keyForm: KeyForm?
    /// How it is signed in to in a terminal shows, and whether that is looked at.
    private(set) var isInTerminal = false
    private(set) var isChecking = false
    /// It was, and they aren't yet.
    private(set) var isStillOut = false
    @ObservationIgnored private var previewing: Task<Void, Never>?
    @ObservationIgnored let app: AppModel
    @ObservationIgnored let core: FirstSetUp

    let id: String

    @MainActor
    @Observable
    final class Entry {
        var text: String
        var account = ""
        let wantsAccount: Bool
        fileprivate(set) var isSaving = false
        fileprivate(set) var error: String?
        /// Turned, it takes the keyboard back.
        fileprivate(set) var takesKeyboard = 0
        @ObservationIgnored var hasKeyboard = false

        init(text: String, wantsAccount: Bool) {
            self.text = text
            self.wantsAccount = wantsAccount
        }

        var isWhole: Bool { !trimmed(text).isEmpty && (!wantsAccount || !trimmed(account).isEmpty) }
    }

    private static let ollama = "http://localhost:11434"

    init(app: AppModel, core: FirstSetUp, row: SetUpRow) {
        self.app = app
        self.core = core
        self.row = row
        id = row.id
        lookAtKey()
    }

    fileprivate func take(_ row: SetUpRow, isPast: Bool) {
        guard row != self.row || isPast != self.isPast else { return }
        self.row = row
        self.isPast = isPast
        if case .signIn = row.does, !isPast {
            keyForm?.offer(row.keyProviders)
        } else {
            keyForm = nil
            isInTerminal = false
        }
        if isPast { entry = nil }
        if preview == nil { lookAtKey() }
    }

    private func lookAtKey() {
        guard case .key(hasKey: true) = row.does, previewing == nil else { return }
        previewing = Task {
            preview = await core.keyPreview(id: id) ?? "•••••••"
            previewing = nil
        }
    }

    // MARK: A key, or an address

    var takesAddress: Bool { if case .address = row.does { true } else { false } }

    func open() {
        entry = takesAddress
            ? Entry(text: Self.ollama, wantsAccount: false) : Entry(text: "", wantsAccount: row.wantsAccount)
    }

    func close() {
        if entry?.isSaving == false { entry = nil }
    }

    func save() {
        guard let entry, !entry.isSaving, entry.isWhole else { return }
        entry.isSaving = true
        entry.error = nil
        let (text, account) = (trimmed(entry.text), entry.wantsAccount ? trimmed(entry.account) : nil)
        Task {
            let failed =
                takesAddress
                ? await core.saveAddress(id: id, address: text)
                : await core.saveKey(id: id, key: text, account: account)
            entry.isSaving = false
            if let failed {
                entry.error = failed
                entry.takesKeyboard += 1
                return
            }
            if self.entry === entry { self.entry = nil }
            preview = nil
            lookAtKey()
        }
    }

    // MARK: Signing in

    func signIn(by login: AgentLogin) {
        switch login {
        case .browser, .apiKey: core.signIn(id: id)
        case .command: (isInTerminal, isStillOut) = (!isInTerminal, false)
        case .providerKey:
            guard keyForm == nil else { return keyForm = nil }
            keyForm = KeyForm(core: app.core, agent: id, account: nil, providers: row.keyProviders) { [weak self] in
                self?.keyForm = nil
            }
        }
    }

    func check() {
        guard !isChecking else { return }
        isChecking = true
        Task {
            isStillOut = await !core.checkSignIn(id: id)
            isChecking = false
        }
    }
}

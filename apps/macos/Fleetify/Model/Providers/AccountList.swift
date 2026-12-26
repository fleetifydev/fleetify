import FleetifyCore
import Observation

/// The accounts of an agent or a provider (`accounts-manager.tsx`).
@MainActor
@Observable
final class AccountList {
    /// How an account of an agent is signed in, and how far that is.
    struct Login: Equatable {
        var kind: AgentLogin?
        var keyProviders: [AgentKeyProvider] = []
        /// The agent's own login is signed in over the list.
        var isSystemAbove = false
        var signIns: [AgentSignIn] = []
    }

    /// What the accounts are of.
    let of: String
    let name: String
    let isAgent: Bool
    private(set) var login: Login
    /// `nil` until they are read.
    private(set) var accounts: [ProviderAccount]?
    /// What the new one is to be called.
    var label = ""
    private(set) var isAdding = false
    /// The account that something is done with.
    private(set) var busy: String?
    /// The keys that are typed, by account.
    private var keys: [String: String] = [:]
    /// The account that a provider's key is typed in for.
    private(set) var keyForm: (account: String, form: KeyForm)?
    /// Something about them is another now.
    @ObservationIgnored private let changed: () -> Void
    /// How often the list was asked for.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private let core: Core

    init(
        core: Core,
        of: String,
        name: String = "",
        isAgent: Bool,
        login: Login = Login(),
        changed: @escaping () -> Void
    ) {
        self.core = core
        self.of = of
        self.name = name
        self.isAgent = isAgent
        self.login = login
        self.changed = changed
        load()
    }

    func take(_ login: Login) {
        guard login != self.login else { return }
        let done = { (login: Login) in Set(login.signIns.filter { $0.phase == .done }.map(\.account)) }
        let hasNew = !done(login).subtracting(done(self.login)).isEmpty
        self.login = login
        keyForm?.form.offer(login.keyProviders)
        if hasNew { reload() }
    }

    private func load() {
        asked += 1
        let mine = asked
        Task {
            let read = await core.providerAccounts(of: of)
            guard mine == asked else { return }
            // What was read before stays.
            accounts = read ?? accounts ?? []
            keys = keys.filter { key, _ in accounts?.contains { $0.id == key } == true }
        }
    }

    private func reload() {
        load()
        changed()
    }

    // MARK: How each stands

    /// What the core knows a sign-in by: nothing for the agent's own login.
    private func signedInBy(_ account: ProviderAccount) -> String? { account.isSystem ? nil : account.id }

    func signIn(of account: ProviderAccount) -> AgentSignIn? {
        let id = signedInBy(account)
        return login.signIns.first { $0.account == id }
    }

    func isBusy(_ account: ProviderAccount) -> Bool { busy == account.id }

    func canSignIn(_ account: ProviderAccount) -> Bool {
        guard isAgent, let kind = login.kind, kind != .command else { return false }
        return !isRunning(signIn(of: account)) && !(account.isSystem && login.isSystemAbove)
    }

    /// It is signed in with a key that is typed right here.
    func takesKey(_ account: ProviderAccount) -> Bool { !isAgent && account.isManaged }

    // MARK: A new one

    /// The agent has one login only, of its own.
    var hasOneLogin: Bool { isAgent && login.kind == .command }

    var canAdd: Bool { !isAdding && !trimmed(label).isEmpty }

    func add(in app: AppModel) {
        guard canAdd else { return }
        isAdding = true
        let label = trimmed(label)
        Task {
            let added = await core.addProviderAccount(of: of, isAgent: isAgent, label: label)
            isAdding = false
            switch added {
            case .added(let id):
                self.label = ""
                start(id)
            case .failed(let why): app.tell("Couldn't add the account", why)
            }
        }
    }

    /// Goes on with a new account: it is to be signed in next.
    private func start(_ id: String) {
        guard isAgent else { return reload() }
        switch login.kind {
        case .browser: core.signInAgent(agent: of, account: id)
        case .providerKey: openKeyForm(id, signedInBy: id)
        default: break
        }
        load()
    }

    // MARK: Signing in

    func startSignIn(_ account: ProviderAccount) {
        if login.kind != .providerKey {
            core.signInAgent(agent: of, account: signedInBy(account))
        } else if keyForm?.account == account.id {
            keyForm = nil
        } else {
            openKeyForm(account.id, signedInBy: signedInBy(account))
        }
    }

    func cancelSignIn(_ account: ProviderAccount) {
        core.cancelAgentSignIn(agent: of, account: signedInBy(account))
    }

    func send(code: String, for account: ProviderAccount) {
        core.sendSignInCode(agent: of, account: signedInBy(account), code: code)
    }

    private func openKeyForm(_ id: String, signedInBy account: String?) {
        // The sign-in that this is has the list read again.
        let form = KeyForm(core: core, agent: of, account: account, providers: login.keyProviders) { [weak self] in
            if self?.keyForm?.account == id { self?.keyForm = nil }
        }
        keyForm = (id, form)
    }

    // MARK: What is done with one

    /// Does `work` with the account, which can't be used meanwhile.
    private func run(_ account: ProviderAccount, _ work: @escaping @MainActor () async -> Void) {
        busy = account.id
        Task {
            await work()
            if busy == account.id { busy = nil }
        }
    }

    func makeMain(_ account: ProviderAccount, in app: AppModel) {
        guard isAgent, !account.isSignedIn else { return setMain(account) }
        app.ask(
            Dialog(
                title: "\"\(account.label)\" isn't signed in. Make it the main account anyway?",
                message: "New sessions will ask you to sign in first.",
                agree: "Set main"
            ) { [weak self] _ in self?.setMain(account) }
        )
    }

    private func setMain(_ account: ProviderAccount) {
        run(account) { [self] in
            await core.makeMainAccount(of: of, id: account.id)
            reload()
        }
    }

    func remove(_ account: ProviderAccount, anyway: Bool = false, in app: AppModel) {
        run(account) { [self] in
            switch await core.deleteProviderAccount(of: of, isAgent: isAgent, id: account.id, anyway: anyway) {
            case .gone: reload()
            case .inUse(let sessions):
                app.ask(
                    Dialog(
                        title: "\(sessions) session(s) still use \"\(account.label)\".",
                        message: "Delete anyway and fall them back to System?",
                        agree: "Delete",
                        isDestructive: true
                    ) { [weak self] _ in self?.remove(account, anyway: true, in: app) }
                )
            case .failed(let why):
                app.tell("Couldn't delete \"\(account.label)\"", why)
                reload()
            }
        }
    }

    subscript(typedFor account: String) -> String {
        get { keys[account] ?? "" }
        set { keys[account] = newValue }
    }

    func canSaveKey(_ account: ProviderAccount) -> Bool { !isBusy(account) }

    func saveKey(_ account: ProviderAccount, in app: AppModel) {
        let key = trimmed(self[typedFor: account.id])
        guard !key.isEmpty, canSaveKey(account) else { return }
        run(account) { [self] in
            if let why = await core.saveAccountKey(of: of, id: account.id, key: key) {
                app.tell("Couldn't save the key", why)
            } else {
                keys[account.id] = nil
                reload()
            }
        }
    }
}

/// Whether a sign-in goes on.
func isRunning(_ signIn: AgentSignIn?) -> Bool {
    switch signIn?.phase {
    case .starting, .waiting, .checking: true
    case .done, .failed, .cancelled, nil: false
    }
}

/// Takes the key of a provider that an agent is to use
/// (`provider-key-form.tsx`).
@MainActor
@Observable
final class KeyForm {
    let provider: Choices
    var key = "" {
        didSet { if key != oldValue { error = nil } }
    }
    private(set) var isBusy = false
    private(set) var error: String?
    @ObservationIgnored private let agent: String
    @ObservationIgnored private let account: String?
    /// The agent was signed in with it.
    @ObservationIgnored private let taken: () -> Void
    @ObservationIgnored private let core: Core

    init(
        core: Core,
        agent: String,
        account: String?,
        providers: [AgentKeyProvider],
        taken: @escaping () -> Void
    ) {
        self.core = core
        self.agent = agent
        self.account = account
        self.taken = taken
        provider = Choices("Model provider", Self.options(providers))
    }

    private static func options(_ providers: [AgentKeyProvider]) -> [Choices.Option] {
        providers.map { Choices.Option(id: $0.id, name: $0.label) }
    }

    /// The providers, as they were last found.
    func offer(_ providers: [AgentKeyProvider]) { provider.offer(Self.options(providers)) }

    var canSave: Bool { !isBusy && !trimmed(key).isEmpty }

    func save() {
        guard canSave, let provider = provider.value else { return }
        isBusy = true
        error = nil
        let key = trimmed(key)
        Task {
            let failed = await core.addAgentKey(agent: agent, account: account, provider: provider, key: key)
            isBusy = false
            guard failed == nil else { return error = failed }
            self.key = ""
            taken()
        }
    }
}

/// One of several values, picked from a list that opens under its field
/// (`shared/themed-select.tsx`).
@MainActor
@Observable
final class Choices {
    struct Option: Equatable {
        let id: String
        let name: String
    }

    let name: String
    /// The first of the values says what to pick, and is none itself.
    let hasHint: Bool
    private(set) var options: [Option]
    private(set) var picked: Int = 0
    /// The one that the keyboard is on, while the list is open.
    private(set) var on: Int?

    /// Is told of each one that the user picks.
    @ObservationIgnored var changed: (String) -> Void = { _ in }

    init(_ name: String, _ options: [Option], picked: String? = nil, hasHint: Bool = false) {
        self.name = name
        self.hasHint = hasHint
        self.options = options
        self.picked = options.firstIndex { $0.id == picked } ?? 0
    }

    /// What is picked: the first until the user picks another.
    var value: String? { (options.indices.contains(picked) ? options[picked] : options.first)?.id }

    var shown: String { options.first { $0.id == value }?.name ?? "" }

    /// Has another one be picked, which nobody is told of.
    func show(_ id: String) {
        if let nth = options.firstIndex(where: { $0.id == id }) { picked = nth }
    }

    /// Offers others. What is picked stays where it is among them.
    func offer(_ options: [Option]) {
        guard options != self.options else { return }
        let value = value
        self.options = options
        picked = options.firstIndex { $0.id == value } ?? 0
        if on != nil { open() }
    }

    /// The first that can be picked.
    private var least: Int { hasHint ? 1 : 0 }

    func open() { on = min(max(picked, least), options.count - 1) }

    func pick(_ nth: Int) {
        guard options.indices.contains(nth), nth >= least else { return }
        picked = nth
        changed(options[nth].id)
    }

    /// Where a key leads to in the open list.
    enum Way { case up, down, first, last }

    func move(_ way: Way) {
        let last = max(0, options.count - 1)
        let first = min(least, last)
        switch way {
        case .up: on = max(first, (on ?? last + 1) - 1)
        case .down: on = min(last, (on ?? first - 1) + 1)
        case .first: on = first
        case .last: on = last
        }
    }
}

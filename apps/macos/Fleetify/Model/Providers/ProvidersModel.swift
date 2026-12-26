import AppKit
import FleetifyCore
import Observation

/// Settings → Providers: the agents that run as programs, the providers that are
/// reached with a key, and the model that new sessions start with.
@MainActor
@Observable
final class ProvidersModel {
    /// What the tab that shows knows. It is read anew each time that it opens.
    enum Shown {
        case agents(AgentCards)
        case models(ProviderCards)
    }

    let standard: ModelPicking
    private(set) var tab: ProvidersTab
    private(set) var shown: Shown
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        standard = ModelPicking(of: core.defaultModel())
        let tab = core.providersTab()
        self.tab = tab
        shown = Self.shown(tab, core)
    }

    func show(_ tab: ProvidersTab) {
        guard tab != self.tab else { return }
        self.tab = tab
        shown = Self.shown(tab, core)
        core.setProvidersTab(tab: tab)
    }

    private static func shown(_ tab: ProvidersTab, _ core: Core) -> Shown {
        switch tab {
        case .agents: .agents(AgentCards(core: core))
        case .models: .models(ProviderCards(core: core))
        }
    }
}

// MARK: The model that is picked

/// Has the user pick a model, and how hard it thinks.
@MainActor
@Observable
final class ModelPicking {
    private(set) var state: DefaultModelState
    /// The group whose models show.
    private(set) var group: String?
    /// The provider behind it, of an agent that reaches several.
    private(set) var source: String?
    var isSourceOpen = false
    /// What the user looks for among the models.
    var query = ""
    @ObservationIgnored private let kept: any PicksModel
    /// What it follows by itself.
    @ObservationIgnored private let standard: DefaultModel?
    /// Is told that something was picked.
    @ObservationIgnored var picked: () -> Void = {}

    /// Whoever has `kept` reads it again when something is new.
    init(of kept: any PicksModel) {
        self.kept = kept
        standard = kept as? DefaultModel
        state = kept.now()
    }

    /// Follows what there is to pick from until the task that calls this is
    /// cancelled.
    func follow() async {
        await withTaskCancellationHandler {
            while await standard?.next() == true { read() }
        } onCancel: {
            standard?.close()
        }
    }

    func read() {
        let now = kept.now()
        if now != state { state = now }
    }

    // MARK: What the picker shows

    /// The picker opens, at the group of what is picked.
    func open() {
        group = nil
        show(state.group ?? "")
        kept.refresh()
    }

    var shown: PickerGroup? { state.groups.first { $0.id == group } ?? state.groups.first }

    func show(_ id: String) {
        guard id != group else { return }
        group = id
        source = nil
        isSourceOpen = false
        query = ""
    }

    /// The provider whose models show, of a group that has several.
    func source(of group: PickerGroup) -> String? {
        if let source, group.sources.contains(where: { $0.id == source }) { return source }
        return group.source
    }

    func show(source id: String) {
        source = id
        isSourceOpen = false
    }

    /// The models of a group that show.
    func models(of group: PickerGroup) -> [PickerModel] {
        let source = source(of: group)
        let typed = group.isSearched ? trimmed(query).lowercased() : ""
        return group.models.filter { model in
            guard source == nil || model.source == source else { return false }
            return typed.isEmpty || model.label.lowercased().contains(typed) || model.id.lowercased().contains(typed)
        }
    }

    // MARK: What is picked

    func pick(_ model: PickerModel, of group: PickerGroup) {
        kept.pick(agent: group.agent, model: model.id)
        read()
        picked()
    }

    /// Picks the group that picks a model of its own, or shows another's models.
    func press(_ group: PickerGroup) {
        guard group.picksItself else { return show(group.id) }
        kept.pick(agent: group.id, model: group.id)
        read()
        picked()
    }

    func pick(effort: EffortChoice) {
        kept.pickEffort(level: effort.id)
        read()
        picked()
    }

    func clear() {
        standard?.clear()
        read()
    }
}

/// What a model is picked for.
protocol PicksModel: AnyObject, Sendable {
    func now() -> DefaultModelState
    func pick(agent: String, model: String)
    func pickEffort(level: String)
    /// Asks again which models there are.
    func refresh()
}

extension DefaultModel: PicksModel {}
extension RoutineForm: PicksModel {}

/// What is typed, without the spaces around it.
func trimmed(_ text: String) -> String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

// MARK: The agents

/// The agents that run as programs (`agents-section.tsx`).
@MainActor
@Observable
final class AgentCards {
    /// After this long away the user may have signed in or installed something.
    private static let away: TimeInterval = 5

    private(set) var isThere = false
    private(set) var isLooking = false
    private(set) var hasFailed = false
    private(set) var cards: [AgentCard] = []
    /// Since when the user is in another app.
    @ObservationIgnored private var left: Date?
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        core.lookForAgents(anew: false)
    }

    /// Follows the agents until the task that calls this is cancelled.
    func follow() async {
        let center = NotificationCenter.default
        let leaves = center.addObserver(
            forName: NSApplication.didResignActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.goesAway() }
        }
        let returns = center.addObserver(
            forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.comesBack() }
        }
        defer {
            center.removeObserver(leaves)
            center.removeObserver(returns)
        }
        let updates = core.agentTiles()
        await withTaskCancellationHandler {
            while let now = await updates.next() { take(now) }
        } onCancel: {
            updates.close()
        }
    }

    func goesAway(at now: Date = .now) { left = now }

    func comesBack(at now: Date = .now) {
        let isLong = left.map { now.timeIntervalSince($0) >= Self.away } ?? false
        left = nil
        if isLong { lookAgain() } else { core.lookForAgents(anew: false) }
    }

    func lookAgain() {
        core.lookForAgents(anew: true)
        for card in cards { card.lookForPython() }
    }

    private func take(_ now: AgentTiles) {
        (isThere, isLooking, hasFailed) = (now.isThere, now.isLooking, now.hasFailed)
        let known = Dictionary(uniqueKeysWithValues: cards.map { ($0.id, $0) })
        let next = now.agents.map { tile in
            guard let card = known[tile.id] else { return AgentCard(core: core, tile: tile) }
            card.take(tile)
            return card
        }
        if next.map(\.id) != cards.map(\.id) { cards = next }
    }
}

/// One of them.
@MainActor
@Observable
final class AgentCard: Identifiable {
    let id: String
    private(set) var tile: AgentTile
    private(set) var isOpen = false
    /// What the package needs, once it was looked for.
    private(set) var python: FoundPython?
    private(set) var isInstalling = false
    private(set) var installError: String?
    /// The package's key, as it is typed.
    var key = "" {
        didSet { if key != oldValue { keyError = nil } }
    }
    private(set) var isSaving = false
    private(set) var keyError: String?
    /// The user puts another key in the place of the saved one.
    private(set) var replacesKey = false
    /// There while the card is open.
    private(set) var accounts: AccountList?
    private(set) var keyForm: KeyForm?
    @ObservationIgnored private var looking: Task<Void, Never>?
    @ObservationIgnored private let core: Core

    init(core: Core, tile: AgentTile) {
        self.core = core
        self.tile = tile
        id = tile.id
    }

    func take(_ tile: AgentTile) {
        guard tile != self.tile else { return }
        self.tile = tile
        prepare()
    }

    /// The sign-in of the agent's own login, if there is one.
    var signIn: AgentSignIn? { tile.signIns.first { $0.account == nil } }

    func turn() {
        isOpen.toggle()
        if isOpen {
            lookForPython()
            prepare()
        } else {
            // What was typed or read goes with it.
            accounts = nil
            keyForm = nil
        }
    }

    /// Makes what the open card has of its own ready, and brings it up to date.
    private func prepare() {
        guard isOpen, tile.isInstalled, !tile.isPackage else { return }
        let login = AccountList.Login(
            kind: tile.login,
            keyProviders: tile.keyProviders,
            isSystemAbove: !tile.isSignedIn && tile.login != nil,
            signIns: tile.signIns
        )
        if let accounts {
            accounts.take(login)
        } else {
            accounts = AccountList(core: core, of: id, name: tile.name, isAgent: true, login: login) { [core] in
                core.lookForAgents(anew: true)
            }
        }
        if tile.isSignedIn || tile.login != .providerKey {
            keyForm = nil
        } else if let keyForm {
            keyForm.offer(tile.keyProviders)
        } else {
            keyForm = KeyForm(core: core, agent: id, account: nil, providers: tile.keyProviders) {}
        }
    }

    func enable(_ isOn: Bool) { Task { await core.enableProvider(id: id, on: isOn) } }

    func makeDefault() { Task { await core.makeDefaultProvider(id: id) } }

    func refresh() {
        core.lookForAgents(anew: true)
        lookForPython()
    }

    // MARK: Installing it

    /// Looks for the Python that the package runs on, while the card shows it.
    fileprivate func lookForPython() {
        guard isOpen, tile.isPackage else { return }
        looking?.cancel()
        looking = Task {
            // Only the last answer counts.
            if let found = await core.python(), !Task.isCancelled { python = found }
        }
    }

    func install() {
        guard !isInstalling else { return }
        isInstalling = true
        installError = nil
        Task {
            installError = await core.installAgent(id: id)
            isInstalling = false
        }
    }

    // MARK: Signing in

    func startSignIn() { core.signInAgent(agent: id, account: nil) }

    func cancelSignIn() { core.cancelAgentSignIn(agent: id, account: nil) }

    func send(code: String) { core.sendSignInCode(agent: id, account: nil, code: code) }

    var canSaveKey: Bool { !isSaving && !trimmed(key).isEmpty }

    func replaceKey() {
        replacesKey = true
        key = ""
        keyError = nil
    }

    /// Keeps the package's key. It turns the agent on too.
    func saveKey() {
        guard canSaveKey else { return }
        isSaving = true
        keyError = nil
        let saved = trimmed(key)
        Task {
            let failed = await core.savePackageKey(key: saved)
            isSaving = false
            guard failed == nil else { return keyError = failed }
            replacesKey = false
            key = ""
        }
    }
}

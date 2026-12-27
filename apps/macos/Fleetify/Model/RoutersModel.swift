import FleetifyCore
import Observation

/// Settings → Routers: whether tasks are routed, what picks the model and what
/// carries the calls, and the services for it.
@MainActor
@Observable
final class RoutersModel {
    /// Nothing until they were read once.
    private(set) var settings: RouterSettings?
    private(set) var cards: [RouterCard] = []
    /// The changes of each role that go on.
    @ObservationIgnored private var pickings: [RouterRole: RolePicking] = [:]
    @ObservationIgnored private let updates: RouterServicesUpdates
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        updates = core.routerServices()
        read()
    }

    /// Follows the services until the task that calls this is cancelled.
    func follow() async {
        await withTaskCancellationHandler {
            while await updates.next() { read() }
        } onCancel: { [updates] in
            updates.close()
        }
    }

    /// Takes what is known now. What was changed is, once the change returns.
    private func read() {
        guard let now = updates.now(), now != settings else { return }
        settings = now
        let known = Dictionary(uniqueKeysWithValues: cards.map { ($0.id, $0) })
        let next = now.services.map { service in
            guard let card = known[service.id] else {
                return RouterCard(core: core, service: service) { [weak self] in self?.read() }
            }
            card.take(service)
            return card
        }
        if next.map(\.id) != cards.map(\.id) { cards = next }
    }

    /// Turns smart routing on or off.
    func turn() {
        guard let settings else { return }
        core.turnRouting(on: !settings.isOn)
        read()
    }

    func picking(of role: RouterRole) -> RolePicking {
        if let known = pickings[role] { return known }
        let picking = RolePicking(core: core, role: role) { [weak self] in self?.read() }
        pickings[role] = picking
        return picking
    }
}

// MARK: What is put to use

/// Puts a service to use.
@MainActor
@Observable
final class RolePicking {
    private(set) var isBusy = false
    private(set) var error: String?
    @ObservationIgnored private let role: RouterRole
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private let core: Core

    init(core: Core, role: RouterRole, changed: @escaping () -> Void) {
        self.core = core
        self.role = role
        self.changed = changed
    }

    func pick(_ id: String) {
        guard !isBusy else { return }
        isBusy = true
        error = nil
        Task {
            let failed = await core.useRouter(role: role, id: id)
            changed()
            isBusy = false
            error = failed
        }
    }
}

// MARK: A service

/// A service of the list, and the form that connects it.
@MainActor
@Observable
final class RouterCard: Identifiable {
    /// The key that is saved, as much of it as is shown.
    enum SavedKey: Equatable {
        /// It is being looked up.
        case asked
        case known(String)
        case none
    }

    let id: String
    private(set) var service: RouterService
    private(set) var isOpen = false
    private(set) var mode: RouterMode
    private(set) var savedKey = SavedKey.none
    /// The user puts another key in the place of the saved one.
    private(set) var isReplacing = false
    var key = ""
    var address = ""
    /// The model it decides with, typed or picked.
    var model = ""
    /// Those to pick from.
    private(set) var offered: [RoutingModelChoice] = []
    private(set) var isBusy = false
    private(set) var error: String?
    /// The model that is saved, once it is known.
    @ObservationIgnored private var savedModel: String?
    /// How often it was opened: what was asked before is of no use then.
    @ObservationIgnored private var opened = 0
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private let core: Core

    init(core: Core, service: RouterService, changed: @escaping () -> Void) {
        self.core = core
        self.service = service
        self.changed = changed
        id = service.id
        mode = service.mode
    }

    var isConnected: Bool { service.standing == .connected }

    /// What is built in has no form.
    var canOpen: Bool { service.standing != .builtIn }

    /// Looks the key up of one that was connected, or left, while it is open.
    func take(_ service: RouterService) {
        guard service != self.service else { return }
        let wasConnected = isConnected
        self.service = service
        if isOpen, isConnected != wasConnected { askForKey() }
    }

    // MARK: Its form

    func turn() {
        // What goes on ends in the form that began it.
        guard canOpen, !isBusy else { return }
        if isOpen { close() } else { open() }
    }

    private func open() {
        isOpen = true
        error = nil
        opened += 1
        mode = service.mode
        putAddress()
        askForKey()
        if service.model != nil { askForModel() }
    }

    /// Closes the form, which forgets what is typed in it.
    func close() {
        isOpen = false
        isReplacing = false
        error = nil
        key = ""
    }

    private func putAddress() { address = mode == .selfHosted ? service.baseUrl : "" }

    func set(mode: RouterMode) {
        self.mode = mode
        error = nil
        putAddress()
    }

    /// Asks how the saved key begins and ends.
    private func askForKey() {
        guard isConnected else { return savedKey = .none }
        savedKey = .asked
        let mine = opened
        Task {
            let preview = await core.routerKeyPreview(id: id)
            guard isOpen, mine == opened else { return }
            savedKey = preview.map(SavedKey.known) ?? .none
        }
    }

    private func askForModel() {
        savedModel = nil
        model = ""
        offered = core.routingModelChoices(id: id, saved: "")
        let mine = opened
        Task {
            guard let saved = await core.routingModel(id: id), mine == opened else { return }
            // What was typed or picked meanwhile stays.
            if trimmed(model).isEmpty { model = saved }
            savedModel = saved
            offered = core.routingModelChoices(id: id, saved: saved)
        }
    }

    func replaceKey() { isReplacing = true }

    /// What shows in place of the field for the key: the saved one, or nothing
    /// while that is looked up. `nil` where a key can be typed.
    var shownKey: String? {
        guard !isReplacing else { return nil }
        switch savedKey {
        case .asked: return ""
        case .known(let preview): return preview
        case .none: return nil
        }
    }

    // MARK: Saving it

    func save() {
        guard !isBusy else { return }
        error = nil
        let draft = RouterDraft(
            mode: mode,
            key: trimmed(key),
            baseUrl: trimmed(address),
            model: trimmed(model),
            savedModel: savedModel
        )
        switch core.routerSaving(id: id, draft: draft) {
        case .refused(let why): error = why
        case .needsKey(let why):
            error = why
            replaceKey()
        case .nothing: close()
        case .goes: run { [core, id] in await core.saveRouter(id: id, draft: draft) }
        }
    }

    func disconnect() {
        guard !isBusy else { return }
        error = nil
        run { [core, id] in
            await core.disconnectRouter(id: id)
            return nil
        }
    }

    /// Does this. The form closes, or says what went wrong.
    private func run(_ work: @escaping @MainActor () async -> String?) {
        isBusy = true
        Task {
            let failed = await work()
            changed()
            isBusy = false
            if failed == nil { close() } else { error = failed }
        }
    }
}

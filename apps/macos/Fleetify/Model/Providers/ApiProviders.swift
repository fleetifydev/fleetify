import FleetifyCore
import Observation

/// The providers that are reached with a key, and local models
/// (`models-section.tsx`).
@MainActor
@Observable
final class ProviderCards {
    enum Card: Identifiable {
        case keyed(ProviderCard)
        case cloudflare(CloudflareCard)

        var id: String {
            switch self {
            case .keyed(let card): card.id
            case .cloudflare(let card): card.id
            }
        }

        @MainActor
        fileprivate func take(_ tile: ProviderTile) {
            switch self {
            case .keyed(let card): card.take(tile)
            case .cloudflare(let card): card.take(tile)
            }
        }
    }

    private(set) var isThere = false
    private(set) var remote: [Card] = []
    private(set) var ollama: OllamaCard?
    @ObservationIgnored private let updates: ProviderTilesUpdates
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        updates = core.providerTiles()
    }

    /// Follows the providers until the task that calls this is cancelled.
    func follow() async {
        await withTaskCancellationHandler { [updates] in
            while let now = await updates.next() { take(now) }
        } onCancel: { [updates] in
            updates.close()
        }
    }

    private func take(_ now: ProviderTiles) {
        isThere = now.isThere
        let known = Dictionary(uniqueKeysWithValues: remote.map { ($0.id, $0) })
        let next = now.remote.map { tile in
            guard let card = known[tile.id] else { return card(of: tile) }
            card.take(tile)
            return card
        }
        if next.map(\.id) != remote.map(\.id) { remote = next }
        if let tile = now.local {
            if let ollama { ollama.take(tile, now.ollama) } else {
                ollama = OllamaCard(core: core, tile: tile, stage: now.ollama, health: updates)
            }
        } else if ollama != nil {
            ollama = nil
        }
    }

    private func card(of tile: ProviderTile) -> Card {
        let changed = { [updates] in updates.check() }
        return tile.isCloudflare
            ? .cloudflare(CloudflareCard(core: core, tile: tile, changed: changed))
            : .keyed(ProviderCard(core: core, tile: tile, changed: changed))
    }
}

extension Core {
    /// Whether the tile tells of all that was changed.
    fileprivate func isUpToDate(_ tile: ProviderTile) -> Bool {
        isUpToDate(id: tile.id, isOn: tile.isOn, hasKey: tile.hasKey, offered: tile.offered)
    }
}

// MARK: Which models are offered

/// Keeps which models of a provider are on. What was ticked shows at once, and
/// is saved one time after the other.
@MainActor
@Observable
final class Ticks {
    private var tile: ProviderTile
    /// What the user made of it, until it is saved and the tile says so.
    private var wanted: [String]?
    @ObservationIgnored private var isSaving = false
    @ObservationIgnored private let core: Core

    init(core: Core, of tile: ProviderTile) {
        self.core = core
        self.tile = tile
    }

    func take(_ tile: ProviderTile) {
        self.tile = tile
        settle()
    }

    private func settle() {
        if wanted != nil, !isSaving, core.isUpToDate(tile) { wanted = nil }
    }

    /// Those that are on.
    var on: [String] { wanted ?? tile.offered }

    func set(_ on: [String]) {
        wanted = on
        save()
    }

    private func save() {
        guard !isSaving, let on = wanted else { return }
        isSaving = true
        Task {
            await core.offerModels(id: tile.id, models: on)
            isSaving = false
            if wanted == on { settle() } else { save() }
        }
    }
}

/// The models of a provider, and which of them are offered.
@MainActor
@Observable
final class Checklist {
    /// With more models than this they can be looked through.
    private static let many = 12

    var query = ""
    private var tile: ProviderTile
    /// What the provider itself lists.
    private var listed: [ProviderModel]?
    private let ticks: Ticks
    @ObservationIgnored private let core: Core

    init(core: Core, tile: ProviderTile) {
        self.core = core
        self.tile = tile
        ticks = Ticks(core: core, of: tile)
        if tile.listsItsModels { ask() }
    }

    func take(_ tile: ProviderTile) {
        let asks = tile.listsItsModels && !self.tile.listsItsModels
        self.tile = tile
        ticks.take(tile)
        if asks { ask() }
    }

    private func ask() {
        Task {
            if let listed = await core.providerModels(id: tile.id), !listed.isEmpty { self.listed = listed }
        }
    }

    /// The models there are: as the provider lists them, else as the catalogue
    /// does.
    var models: [ProviderModel] { listed ?? tile.models }

    /// Those that are on. None for all of them.
    private var on: [String] { ticks.on }

    var count: Int { on.isEmpty ? models.count : on.count }

    var isLong: Bool { models.count > Self.many }

    /// What the user looks for.
    var typed: String { isLong ? trimmed(query) : "" }

    var groups: [ProviderModelGroup] { groupModels(models: models, query: typed) }

    func isOn(_ model: ProviderModel) -> Bool { on.isEmpty || on.contains(model.id) }

    func turn(_ model: ProviderModel) {
        ticks.set(turnModelOver(offered: on, models: models, model: model.id))
    }
}

// MARK: A provider with a key

@MainActor
@Observable
final class ProviderCard {
    /// What is known of the saved key.
    enum Preview: Equatable {
        case unknown, asked
        case known(String?)

        var text: String? { if case .known(let text) = self { text } else { nil } }
    }

    let id: String
    private(set) var tile: ProviderTile
    private(set) var isOpen = false
    /// The user puts another key in the place of the saved one.
    private(set) var isEditing = false
    var key = ""
    private(set) var preview = Preview.unknown
    /// What came of the key that was tried.
    private(set) var tried: ProviderStanding?
    private(set) var isTrying = false
    private(set) var isSaving = false
    /// The key was saved, and the tile may not know of it yet.
    @ObservationIgnored private var isSaved = false
    /// Why the key that is typed in couldn't be saved.
    private(set) var error: String?
    let checklist: Checklist
    /// There while the card is open.
    private(set) var accounts: AccountList?
    /// The key is another now, or gone.
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private let core: Core

    init(core: Core, tile: ProviderTile, changed: @escaping () -> Void) {
        self.core = core
        self.tile = tile
        self.changed = changed
        id = tile.id
        checklist = Checklist(core: core, tile: tile)
    }

    func take(_ tile: ProviderTile) {
        guard tile != self.tile else { return }
        self.tile = tile
        checklist.take(tile)
        settle()
    }

    func turn() {
        isOpen.toggle()
        guard isOpen else { return accounts = nil }
        accounts = AccountList(core: core, of: id, isAgent: false, changed: changed)
        if tile.hasKey, preview == .unknown || preview == .known(nil) { lookAtKey() }
    }

    func enable(_ isOn: Bool) { Task { await core.enableProvider(id: id, on: isOn) } }

    func makeDefault() { Task { await core.makeDefaultProvider(id: id) } }

    // MARK: Its key

    /// The key can be there though saving it failed later on.
    var showsSaved: Bool { tile.hasKey && !isEditing && error == nil }

    var canLeave: Bool { isEditing || (tile.hasKey && error != nil) }

    private var hasTyped: Bool { !trimmed(key).isEmpty }

    var canTry: Bool { hasTyped && !isTrying }

    var canSave: Bool { hasTyped && !isSaving }

    private func lookAtKey() {
        preview = .asked
        Task {
            let text = await core.providerKeyPreview(id: id)
            // A key saved meanwhile is another.
            if preview == .asked { preview = .known(text) }
        }
    }

    func edit() { isEditing = true }

    /// Goes back to the saved key.
    func leave() {
        isEditing = false
        error = nil
        key = ""
    }

    func save() {
        guard canSave else { return }
        isSaving = true
        let saved = trimmed(key)
        Task {
            let failed = await core.saveProviderKey(id: id, key: saved)
            guard failed == nil else {
                isSaving = false
                // What was typed stays, to try it again.
                return error = failed
            }
            isSaved = true
            settle()
        }
    }

    /// Leaves the form once the card knows of the key that was saved.
    private func settle() {
        guard isSaved, core.isUpToDate(tile) else { return }
        (isSaved, isSaving) = (false, false)
        preview = .unknown
        leave()
        changed()
    }

    func disconnect() {
        error = nil
        Task {
            await core.removeProviderKey(id: id)
            preview = .unknown
            tried = nil
            changed()
        }
    }

    /// Tries the key that is typed in.
    func tryKey() {
        guard canTry else { return }
        isTrying = true
        tried = nil
        let typed = trimmed(key)
        Task {
            tried = await core.tryProviderKey(id: id, key: typed)
            isTrying = false
        }
    }
}

// MARK: Cloudflare

/// Workers AI, which takes a token and the account it is of
/// (`cloudflare-card.tsx`).
@MainActor
@Observable
final class CloudflareCard {
    let id: String
    private(set) var tile: ProviderTile
    private(set) var isOpen: Bool
    private(set) var isEditing = false
    var token = ""
    var account = ""
    private(set) var isBusy = false
    /// It was connected, and the tile may not know of it yet.
    @ObservationIgnored private var isConnected = false
    private(set) var error: String?
    let checklist: Checklist
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private let core: Core

    init(core: Core, tile: ProviderTile, changed: @escaping () -> Void) {
        self.core = core
        self.tile = tile
        self.changed = changed
        id = tile.id
        isOpen = !tile.hasKey
        checklist = Checklist(core: core, tile: tile)
    }

    func take(_ tile: ProviderTile) {
        guard tile != self.tile else { return }
        self.tile = tile
        checklist.take(tile)
        settle()
    }

    func turn() { isOpen.toggle() }

    func enable(_ isOn: Bool) { Task { await core.enableProvider(id: id, on: isOn) } }

    /// A token that was saved without its account is no connection.
    var showsSaved: Bool { tile.hasKey && !isEditing && !isBusy && error == nil }

    var canLeave: Bool { (tile.isOn && isEditing) || (tile.hasKey && error != nil) }

    var canConnect: Bool { !isBusy && !trimmed(token).isEmpty && !trimmed(account).isEmpty }

    /// Starts over with empty fields.
    func edit(_ isEditing: Bool) {
        self.isEditing = isEditing
        error = nil
        token = ""
        account = ""
    }

    func connect() {
        guard canConnect else { return }
        isBusy = true
        error = nil
        let (token, account) = (trimmed(token), trimmed(account))
        Task {
            let failed = await core.connectCloudflare(token: token, account: account)
            guard failed == nil else {
                isBusy = false
                return error = failed
            }
            isConnected = true
            settle()
        }
    }

    /// Leaves the form once the card knows that it is connected.
    private func settle() {
        guard isConnected, core.isUpToDate(tile) else { return }
        (isConnected, isBusy) = (false, false)
        edit(false)
        changed()
    }

    func disconnect() {
        Task {
            await core.disconnectCloudflare()
            edit(false)
            changed()
        }
    }
}

import FleetifyCore
import Observation

/// Ollama, which runs models on this Mac (`ollama-card.tsx`).
@MainActor
@Observable
final class OllamaCard {
    let id: String
    private(set) var tile: ProviderTile
    private(set) var stage: OllamaStage
    private(set) var isOpen: Bool
    /// The address it answers at.
    private(set) var baseUrl: String?
    private(set) var isProbing = false
    private(set) var models: [OllamaModel] = []
    /// Whether it wants a key, or another one.
    private(set) var wantsKey = false
    var key = ""
    /// What the saved key looks like.
    private(set) var preview: String?
    private(set) var isSaving = false
    /// Why the key couldn't be saved.
    private(set) var keyError: String?
    /// Where more models come from, once it runs.
    private(set) var library: OllamaLibrary?
    private let ticks: Ticks
    /// What it was before it was looked for again.
    @ObservationIgnored private var before: Int
    /// How many times it was asked: only the last answer counts.
    @ObservationIgnored private var probes = 0
    @ObservationIgnored private let health: ProviderTilesUpdates
    @ObservationIgnored private let core: Core

    init(core: Core, tile: ProviderTile, stage: OllamaStage, health: ProviderTilesUpdates) {
        self.core = core
        self.tile = tile
        self.stage = stage
        self.health = health
        id = tile.id
        isOpen = Self.opens(stage)
        before = Self.kind(stage)
        ticks = Ticks(core: core, of: tile)
        probe()
        lookAtKey()
        prepare()
    }

    /// Whether the card opens by itself: there is something to see.
    private static func opens(_ stage: OllamaStage) -> Bool {
        switch stage {
        case .running, .installer, .starting, .timedOut: true
        case .looking, .missing, .failed: false
        }
    }

    /// The stages that differ only in what they tell are one.
    private static func kind(_ stage: OllamaStage) -> Int {
        switch stage {
        case .looking: 0
        case .missing: 1
        case .installer, .starting, .timedOut: 2
        case .running: 3
        case .failed: 4
        }
    }

    func take(_ tile: ProviderTile, _ stage: OllamaStage) {
        if tile != self.tile {
            self.tile = tile
            ticks.take(tile)
        }
        guard stage != self.stage else { return }
        let isOther = Self.kind(stage) != Self.kind(self.stage)
        self.stage = stage
        guard isOther else { return }
        // Each look has it be looked for: one that is still the same stays as the
        // user left it.
        if Self.opens(stage), Self.kind(stage) != before { isOpen = true }
        if stage != .looking { before = Self.kind(stage) }
        if !isProbing, models.isEmpty, !wantsKey { probe() }
        prepare()
    }

    private func prepare() {
        guard library == nil, isOpen, isRunning else { return }
        library = OllamaLibrary(core: core) { [weak self] in self?.probe() }
        bringUpToDate()
    }

    private func bringUpToDate() { library?.take(base: baseUrl, installed: models.map(\.name)) }

    var isRunning: Bool { if case .running = stage { true } else { false } }

    func turn() {
        isOpen.toggle()
        prepare()
    }

    /// Asks which models there are, and which are loaded.
    private func probe() {
        probes += 1
        isProbing = true
        let nth = probes
        Task {
            let found = await core.findOllama(base: baseUrl)
            guard probes == nth else { return }
            isProbing = false
            guard let found else { return }
            baseUrl = found.baseUrl ?? baseUrl
            models = found.models
            wantsKey = found.wantsKey
            if wantsKey { isOpen = true }
            prepare()
            bringUpToDate()
        }
    }

    // MARK: What the header says

    var wanted: OllamaKey? { wantsKey ? (preview == nil ? .missing : .refused) : nil }

    var standing: ProviderStanding { standingOfOllama(stage: stage, key: wanted) }

    var about: String {
        let url = baseUrl ?? tile.baseUrl
        guard case .running(let counted) = stage else { return "\(url) · local LLM runtime" }
        let count = models.isEmpty ? Int(counted) : models.count
        return "\(count) \(count == 1 ? "model" : "models") · \(url)"
    }

    var canInstall: Bool { stage == .missing && wanted == nil }

    func install() { health.installOllama() }

    func stopWaiting() { health.stopWaitingForOllama() }

    // MARK: Its key

    var canSave: Bool { !isSaving && !trimmed(key).isEmpty }

    private func lookAtKey() {
        Task { preview = await core.providerKeyPreview(id: id) }
    }

    func saveKey() {
        guard canSave else { return }
        isSaving = true
        let saved = trimmed(key)
        Task {
            // It turns the provider on too.
            keyError = await core.saveProviderKey(id: id, key: saved)
            isSaving = false
            guard keyError == nil else { return }
            key = ""
            lookAtKey()
            // What the key opens shows at once.
            probe()
        }
    }

    // MARK: Which of its models are offered

    /// Here none that is on means none.
    func isOn(_ model: OllamaModel) -> Bool { ticks.on.contains(model.name) }

    func turn(_ model: OllamaModel) {
        let on = ticks.on
        let without = on.filter { $0 != model.name }
        ticks.set(without.count == on.count ? on + [model.name] : without)
    }
}

/// The models that Ollama can load, and those it is loading
/// (`ollama-model-browser.tsx`).
@MainActor
@Observable
final class OllamaLibrary {
    private(set) var offered: [PullableModel]
    /// The size of each that is picked.
    private(set) var sizes: [String: Choices] = [:]
    private(set) var pulls = OllamaPulls(running: [], errors: [], changes: 0)
    /// Any model the user names.
    var named = ""
    private var installed: [String] = []
    @ObservationIgnored private var base: String?
    /// A model came or went.
    @ObservationIgnored private let changed: () -> Void
    @ObservationIgnored private let puller: OllamaPuller
    @ObservationIgnored private let core: Core

    init(core: Core, changed: @escaping () -> Void) {
        self.core = core
        self.changed = changed
        puller = core.ollamaPuller()
        offered = []
        offer(core.knownPullableModels())
    }

    /// Follows what is loaded until the task that calls this is cancelled.
    func follow() async {
        async let asked: Void = ask()
        await withTaskCancellationHandler { [puller] in
            while let now = await puller.next() {
                let hasNew = now.changes != pulls.changes
                pulls = now
                if hasNew { changed() }
            }
        } onCancel: { [puller] in
            puller.close()
        }
        await asked
    }

    private func ask() async {
        if let models = await core.pullableModels(), !models.isEmpty { offer(models) }
    }

    private func offer(_ models: [PullableModel]) {
        for model in models {
            let options = model.sizes.map { Choices.Option(id: $0, name: $0) }
            if let known = sizes[model.name] { known.offer(options) } else {
                sizes[model.name] = Choices("Size", options)
            }
        }
        offered = models
    }

    func take(base: String?, installed: [String]) {
        self.base = base
        self.installed = installed
    }

    /// The name to load a model by, in the size that is picked.
    func target(of model: PullableModel) -> String {
        sizes[model.name]?.value.map { "\(model.name):\($0)" } ?? model.name
    }

    /// What was asked for in another size, or by its name.
    var others: [String] {
        let shown = Set(offered.map(target(of:)) + [trimmed(named)])
        return Set(pulls.running.map(\.target) + pulls.errors.map(\.target)).subtracting(shown).sorted()
    }

    func pull(of target: String) -> OllamaPull? { pulls.running.first { $0.target == target } }

    func error(of target: String) -> String? { pulls.errors.first { $0.target == target }?.why }

    func isInstalled(_ target: String) -> Bool { hasOllamaModel(target: target, installed: installed) }

    func pull(_ target: String) { puller.pull(target: target, base: base) }

    func cancel(_ target: String) { puller.cancel(target: target) }

    func delete(_ target: String) { puller.delete(target: target, base: base) }
}

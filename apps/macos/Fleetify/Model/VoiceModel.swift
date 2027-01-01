import FleetifyCore
import Observation

/// Settings → Voice: what writes down what is said.
@MainActor
@Observable
final class VoiceModel {
    /// What there is to pick from.
    let choices: VoiceChoices
    private(set) var settings: VoiceSettings
    /// The models for this computer and the picked language. Nothing until they
    /// were looked for once.
    private(set) var whisper: WhisperState?
    let language: Choices
    /// Names and words to listen for. `CodeArea` takes it for closed as `nil`.
    var vocabulary: String? {
        didSet { if let vocabulary { settings = core.setVocabulary(words: vocabulary) } }
    }
    /// One for each provider, in their order.
    private let keys: [VoiceKeyModel]
    @ObservationIgnored private let updates: WhisperModelsUpdates
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        choices = core.voiceChoices()
        let settings = core.voiceSettings()
        self.settings = settings
        vocabulary = settings.vocabulary
        let languages = choices.languages.map { Choices.Option(id: $0.code, name: $0.name) }
        language = Choices("Language", languages, picked: settings.language)
        keys = choices.providers.map { VoiceKeyModel(core: core, provider: $0) }
        updates = core.whisperModels()
        read()
        language.changed = { [weak self] code in
            guard let self else { return }
            // `settings` alone is the constant above.
            self.settings = core.pickVoiceLanguage(code: code)
            // Some models know one language only.
            read()
        }
    }

    /// Follows the models until the task that calls this is cancelled.
    func follow() async {
        await withTaskCancellationHandler {
            while await updates.next() { read() }
        } onCancel: { [updates] in
            updates.close()
        }
    }

    private func read() {
        let now = updates.now()
        if now != whisper { whisper = now }
    }

    func pick(_ engine: VoiceEngine) { settings = core.pickVoiceEngine(engine: engine) }

    /// The provider whose key and models are shown.
    var provider: VoiceProviderChoice? { choices.providers.first { $0.provider == settings.provider } }

    /// Its key.
    var key: VoiceKeyModel? { keys.first { $0.provider == settings.provider } }

    func pick(_ provider: VoiceProvider) {
        for key in keys { key.stopEditing() }
        settings = core.pickVoiceProvider(provider: provider)
    }

    func pick(model id: String) { settings = core.pickVoiceModel(id: id) }

    /// Brings a model to this computer. That goes on when the page closes.
    func download(_ id: String) {
        core.downloadWhisperModel(id: id)
        read()
    }

    func cancel(_ id: String) { core.cancelWhisperModel(id: id) }
}

/// The user's own key for a provider that writes down speech.
@MainActor
@Observable
final class VoiceKeyModel {
    /// The key that is saved, as much of it as is shown.
    enum Saved: Equatable {
        /// It is being looked up.
        case asked
        case known(String)
        case none
    }

    let provider: VoiceProvider
    let name: String
    private(set) var saved = Saved.asked
    /// The user puts another one in its place.
    private(set) var isEditing = false
    private(set) var isSaving = false
    private(set) var error: String?
    /// What was done, for a moment.
    private(set) var done: String?
    /// What is typed.
    var typed = "" {
        didSet { if typed != oldValue { error = nil } }
    }
    @ObservationIgnored private var forgets: Task<Void, Never>?
    @ObservationIgnored private let core: Core

    init(core: Core, provider: VoiceProviderChoice) {
        self.core = core
        self.provider = provider.provider
        name = provider.name
        Task {
            let preview = await core.voiceKeyPreview(provider: self.provider)
            // One that was saved meanwhile is the newer one.
            if saved == .asked { saved = Self.saved(preview) }
        }
    }

    private static func saved(_ preview: String?) -> Saved { preview.map(Saved.known) ?? .none }

    var canSave: Bool { !isSaving && !trimmed(typed).isEmpty }

    func edit() {
        isEditing = true
        error = nil
    }

    /// Shows the saved key again, not the field for another one.
    func stopEditing() {
        isEditing = false
        error = nil
    }

    func cancel() {
        typed = ""
        stopEditing()
    }

    func save() {
        if canSave { set(trimmed(typed)) }
    }

    func remove() { set("") }

    /// Saves `key`, or deletes the saved one where it is empty.
    private func set(_ key: String) {
        guard !isSaving else { return }
        isSaving = true
        error = nil
        Task {
            let change = await core.setVoiceKey(provider: provider, key: key)
            isSaving = false
            switch change {
            case .done(let preview):
                saved = Self.saved(preview)
                isEditing = false
                typed = ""
                say(key.isEmpty ? "Key removed" : "Key saved")
            case .failed(let why): error = why
            }
        }
    }

    private func say(_ text: String) {
        done = text
        forgets?.cancel()
        forgets = Task { if await rest(2) { done = nil } }
    }
}

import AppKit
import FleetifyCore
import Observation

/// A part of a plugin's page.
enum PluginTab: String, CaseIterable {
    case overview = "Overview"
    case components = "Components"
    case scopes = "Scopes"
    case settings = "Settings"
    case changelog = "Changelog"
}

/// The page of one plugin (`marketplace/detail/`), over the lists of them.
@MainActor
@Observable
final class PluginPageModel {
    private(set) var look: PluginPageLook
    var tab = PluginTab.overview { didSet { followSecrets() } }
    /// Its secrets, from when they are first shown.
    private(set) var secrets: PluginSecretsModel?
    /// What became of the pictures of its texts, by their addresses.
    private(set) var pictures: [String: PluginPicture] = [:]

    @ObservationIgnored let core: PluginPage
    @ObservationIgnored private let app: Core
    @ObservationIgnored private let tell: (String, String) -> Void

    init(core: PluginPage, app: Core, tell: @escaping (String, String) -> Void) {
        self.core = core
        self.app = app
        self.tell = tell
        look = core.look()
        Task { [weak self] in
            await core.read()
            self?.catchUp()
        }
    }

    var about: PluginAbout? { look.about }

    /// Takes what is known now.
    func catchUp() {
        core.follow()
        let next = core.look()
        if next != look { look = next }
        followSecrets()
    }

    /// The user goes elsewhere. What is being saved goes on, and tells them over
    /// the window if it fails.
    func left() { secrets?.isLeft = true }

    /// The secrets are those of what is installed now.
    private func followSecrets() {
        guard tab == .settings || secrets != nil else { return }
        guard let install = about?.install else { return secrets = nil }
        if let secrets, secrets.id == install.id, secrets.version == install.version { return }
        secrets?.isLeft = true
        secrets = tab == .settings ? PluginSecretsModel(of: install, core: core, tell: tell) : nil
    }

    func turnUpdates(of install: PluginInstallLook) {
        Task { [core, tell] in
            let why = await core.letUpdate(id: install.id, on: !install.updatesItself)
            if let why { tell("Couldn't change how \(install.title) is updated", why) }
        }
    }

    // MARK: Pictures

    /// Loads a picture, once.
    func load(_ address: String) {
        guard pictures[address] == nil else { return }
        guard address.hasPrefix("https:") else {
            return pictures[address] = readPluginPicture(address).map { .here($0) } ?? .missing
        }
        pictures[address] = .underway
        Task { [weak self, app] in
            let data = await app.pluginPicture(address: address)
            // Only a drawing (SVG) isn't one of the first.
            let picture = data.flatMap { readPluginPicture($0) ?? readDrawing($0) }
            self?.pictures[address] = picture.map { .here($0) } ?? .missing
        }
    }
}

enum PluginPicture {
    case underway
    case here(NSImage)
    /// There is none, or none that can be shown.
    case missing
}

/// The secrets of an installed plugin (`detail/SecretsEditor.tsx`). What was
/// given never comes back: a field shows only what is typed.
@MainActor
@Observable
final class PluginSecretsModel {
    let id: String
    let version: String
    private(set) var fields: [PluginSecretKept]
    private var typed: [String: String] = [:]
    /// What something was typed for: also where it is gone again, which stands
    /// for none.
    private var edited: Set<String> = []
    private(set) var isSaving = false
    /// What came of saving them, for a while.
    private(set) var says: String?

    /// The page is gone.
    @ObservationIgnored var isLeft = false
    @ObservationIgnored private let title: String
    @ObservationIgnored private let core: PluginPage
    @ObservationIgnored private let tell: (String, String) -> Void
    @ObservationIgnored private var fading: Task<Void, Never>?

    init(of install: PluginInstallLook, core: PluginPage, tell: @escaping (String, String) -> Void) {
        id = install.id
        version = install.version
        title = install.title
        self.core = core
        self.tell = tell
        // Until it is known what there is.
        fields = core.askedSecrets(id: install.id)
        Task { [weak self, id] in
            if let all = await core.secrets(id: id) { self?.list(all) }
        }
    }

    subscript(secret key: String) -> String {
        get { typed[key] ?? "" }
        set {
            guard newValue != typed[key] ?? "" else { return }
            typed[key] = newValue
            edited.insert(key)
        }
    }

    private func list(_ all: [PluginSecretKept]) {
        guard !all.isEmpty else { return }
        fields = all
        edited.formIntersection(all.map(\.field.key))
    }

    func save() {
        guard !isSaving else { return }
        guard !edited.isEmpty else { return say("No changes") }
        let sent = Dictionary(uniqueKeysWithValues: edited.map { ($0, typed[$0] ?? "") })
        edited = []
        isSaving = true
        says = nil
        Task {
            let saved = await core.saveSecrets(id: id, secrets: sent)
            isSaving = false
            switch saved {
            case .saved(let all):
                // What was typed since then isn't saved yet.
                for key in sent.keys where !edited.contains(key) { typed[key] = nil }
                list(all)
                say("Saved")
            case .failed(let why):
                if isLeft { return tell("Couldn't save the secrets of \(title)", why) }
                edited.formUnion(sent.keys)
                say(why)
            }
        }
    }

    private func say(_ text: String) {
        says = text
        fading?.cancel()
        fading = Task { [weak self] in
            guard (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            self?.says = nil
        }
    }
}

import AppKit
import FleetifyCore
import Observation

/// A page of the settings, in the order they are listed.
enum SettingsTab: String, CaseIterable {
    case account = "Account"
    case general = "General"
    case theme = "Theme"
    case providers = "Providers"
    case plugins = "Plugins"
    case remote = "Remote"
    case voice = "Voice"
    case routers = "Routers"
    case rules = "Rules"
    case tools = "Tools & MCPs"
    case diagnostics = "Diagnostics"

    var icon: Glyph {
        switch self {
        case .account: .user
        case .general: .settings
        case .theme: .palette
        case .providers: .cpu
        case .plugins: .plug
        case .remote: .server
        case .voice: .mic
        case .routers: .route
        case .rules: .fileCode
        case .tools: .webhook
        case .diagnostics: .bug
        }
    }
}

/// The settings while they are open.
@MainActor
@Observable
final class SettingsModel {
    /// What the page that shows knows. It is read anew each time that it opens.
    enum Page {
        case account(AccountModel)
        case general(GeneralModel)
        case theme
        case providers(ProvidersModel)
        case plugins
        case voice(VoiceModel)
        case routers(RoutersModel)
        case remote(RemoteModel)
        case rules(RulesModel)
        case tools(ToolsModel)
        case diagnostics(DiagnosticsModel)
    }

    private(set) var tab: SettingsTab
    private(set) var page: Page
    @ObservationIgnored private let core: Core
    @ObservationIgnored private let servers: ServersModel
    /// The user is to be shown the switch for the modes that never ask.
    @ObservationIgnored private var pointsAtBypass: Bool

    init(core: Core, servers: ServersModel, tab: SettingsTab, pointsAtBypass: Bool) {
        self.core = core
        self.servers = servers
        self.tab = tab
        self.pointsAtBypass = pointsAtBypass
        page = Self.page(tab, core, servers)
    }

    func show(_ tab: SettingsTab) {
        guard tab != self.tab else { return }
        self.tab = tab
        page = Self.page(tab, core, servers)
    }

    private static func page(_ tab: SettingsTab, _ core: Core, _ servers: ServersModel) -> Page {
        switch tab {
        case .account: .account(AccountModel(core: core))
        case .general: .general(GeneralModel(core: core))
        case .theme: .theme
        case .providers: .providers(ProvidersModel(core: core))
        case .plugins: .plugins
        case .rules: .rules(RulesModel(core: core))
        case .diagnostics: .diagnostics(DiagnosticsModel(core: core))
        case .routers: .routers(RoutersModel(core: core))
        case .voice: .voice(VoiceModel(core: core))
        case .remote: .remote(RemoteModel(core: core, servers: servers))
        case .tools: .tools(ToolsModel(core: core))
        }
    }

    /// True once, where the user is to be shown that switch.
    func takesWayToBypass() -> Bool {
        defer { pointsAtBypass = false }
        return pointsAtBypass
    }
}

// MARK: Rules

/// `FLEET.md`, and what the user writes for it.
@MainActor
@Observable
final class RulesModel {
    /// What the file holds. `nil` until it is read.
    private(set) var saved: String?
    /// It couldn't be read. It isn't taken for an empty one, which could be
    /// written over.
    private(set) var hasFailed = false
    /// What the user writes, while they do.
    var draft: String?
    private(set) var isSaving = false
    private(set) var error: String?
    /// Which of the drafts is open.
    @ObservationIgnored private var nth = 0
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        read()
    }

    var canSave: Bool { draft != nil && draft != saved && !isSaving }

    func read() {
        hasFailed = false
        Task {
            saved = await core.fleetRules()
            hasFailed = saved == nil
        }
    }

    func edit() {
        nth += 1
        draft = saved ?? ""
        error = nil
    }

    func cancel() {
        nth += 1
        draft = nil
        error = nil
    }

    func save() {
        guard canSave, let draft else { return }
        let mine = nth
        isSaving = true
        error = nil
        Task {
            let now = await core.saveFleetRules(rules: draft)
            isSaving = false
            if let now { saved = now }
            // The user may have cancelled, and started another.
            guard mine == nth else { return }
            if now == nil {
                error = "Failed to save Fleet rules"
            } else if self.draft == draft {
                // What was typed meanwhile isn't saved yet.
                self.draft = nil
            }
        }
    }
}

// MARK: Diagnostics

/// What support asks for when something goes wrong.
@MainActor
@Observable
final class DiagnosticsModel {
    private(set) var isExporting = false
    private(set) var isOpening = false
    private(set) var isCopied = false
    /// How the last of them went.
    private(set) var outcome: Outcome?
    @ObservationIgnored private var uncopied: Task<Void, Never>?
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
    }

    /// Asks where to, and saves the logs there.
    func export() {
        guard !isExporting else { return }
        outcome = nil
        isExporting = true
        let place = core.logsPlace()
        let panel = NSSavePanel()
        panel.directoryURL = URL(fileURLWithPath: place.folder, isDirectory: true)
        panel.nameFieldStringValue = place.name
        // The page may be left while the panel is open: the logs are saved then too.
        panel.begin { [self] answer in
            guard answer == .OK, let file = panel.url else {
                isExporting = false
                return
            }
            save(to: file.path(percentEncoded: false))
        }
    }

    func save(to path: String) {
        isExporting = true
        Task {
            outcome = await core.saveLogs(path: path)
            isExporting = false
        }
    }

    func openFolder() {
        guard !isOpening else { return }
        outcome = nil
        isOpening = true
        Task {
            outcome = await core.openLogs().map { .failed(why: $0) }
            isOpening = false
        }
    }

    func copy() {
        outcome = nil
        copyToPasteboard(core.diagnosticInfo(language: Locale.preferredLanguages.first ?? "en-US"))
        isCopied = true
        uncopied?.cancel()
        uncopied = Task { if await rest(1.8) { isCopied = false } }
    }
}

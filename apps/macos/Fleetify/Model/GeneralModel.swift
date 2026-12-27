import AppKit
import FleetifyCore
import Observation

/// What Settings → General sets. A change shows at once, and is taken back with
/// the reason if it can't be saved.
@MainActor
@Observable
final class GeneralModel {
    /// What the app's own file holds of this page.
    private struct Settings {
        var on: Set<AppSwitch> = []
        var folder: String?

        mutating func make(_ change: Change) {
            switch change {
            case .turned(let of, true): on.insert(of)
            case .turned(let of, false): on.remove(of)
            case .folder(let folder): self.folder = folder
            }
        }

        /// Has what `change` changes be as it is in `other`.
        mutating func take(_ change: Change, from other: Settings) {
            switch change {
            case .turned(let of, _): make(.turned(of, other.on.contains(of)))
            case .folder: folder = other.folder
            }
        }
    }

    private enum Change {
        case turned(AppSwitch, Bool)
        case folder(String?)

        var of: Setting {
            switch self {
            case .turned(let of, _): .turned(of)
            case .folder: .folder
            }
        }
    }

    enum Setting: Hashable {
        case turned(AppSwitch)
        case folder
    }

    /// The switches under the one for all sessions in other apps.
    enum Rest: Equatable {
        case unread, reading, failed
        case read(agents: [ElsewhereAgent], isSeen: Bool)
    }

    /// What shows, and what the file holds. The first is `nil` until it is read.
    private var shown: Settings?
    @ObservationIgnored private var kept = Settings()
    private(set) var errors: [Setting: String] = [:]
    /// How many changes of a setting are still to be saved.
    @ObservationIgnored private var waiting: [Setting: Int] = [:]
    @ObservationIgnored private var saves: Task<Void, Never>?

    private(set) var hasSound: Bool

    private var sends: [Sending: Bool]
    private var choosing: Set<Sending> = []
    private(set) var sendErrors: [Sending: String] = [:]

    /// Whether they show, which counts as on until it is known.
    private(set) var showsElsewhere = true
    @ObservationIgnored private var knowsElsewhere = false
    private(set) var rest = Rest.unread
    @ObservationIgnored private var turning: Set<ElsewhereSwitch> = []
    private(set) var elsewhereErrors: Set<ElsewhereSwitch> = []

    @ObservationIgnored private let core: Core
    /// The one that was opened last, while it is there.
    private static weak var last: GeneralModel?

    init(core: Core) {
        self.core = core
        hasSound = core.hasCompletionSound()
        sends = [.dashboard: core.isSending(what: .dashboard), .analytics: core.isSending(what: .analytics)]
        Self.last = self
        Task {
            let read = await core.appSettings()
            kept = Settings(on: Set(read.on), folder: read.folder)
            shown = kept
        }
        Task {
            guard let shows = await core.showsElsewhere() else { return }
            // The user may have turned it meanwhile.
            guard !knowsElsewhere, !turning.contains(.all) else { return }
            showsElsewhere = shows
            knowsElsewhere = true
            readRest()
        }
    }

    // MARK: The app's own file

    var isRead: Bool { shown != nil }

    /// Nothing more comes in that would move what is on the page.
    var standsStill: Bool {
        guard isRead else { return false }
        return switch rest {
        case .unread: knowsElsewhere && !showsElsewhere
        case .reading: false
        case .failed, .read: true
        }
    }

    var folder: String? { shown?.folder }

    func isOn(_ of: AppSwitch) -> Bool { shown?.on.contains(of) == true }

    func turn(_ of: AppSwitch) { make(.turned(of, !isOn(of))) }

    func forgetFolder() { make(.folder(nil)) }

    func use(folder: String) { make(.folder(folder)) }

    /// Shows a change, and saves it after those before it. That goes on when the
    /// page is closed.
    private func make(_ change: Change) {
        guard shown != nil else { return }
        shown?.make(change)
        waiting[change.of, default: 0] += 1
        let before = saves
        saves = Task {
            await before?.value
            let failed =
                switch change {
                case .turned(let of, let on): await core.saveSwitch(which: of, on: on)
                case .folder(let folder): await core.saveDefaultFolder(folder: folder)
                }
            saved(change, failed)
        }
    }

    private func saved(_ change: Change, _ failed: String?) {
        errors[change.of] = failed
        if failed == nil { kept.make(change) }
        waiting[change.of, default: 1] -= 1
        // What the user did since shows until that is saved too.
        if waiting[change.of] == 0 { shown?.take(change, from: kept) }
    }

    func askForFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        // The page may be left while the panel is open, and have opened again.
        panel.begin { [self] answer in
            guard answer == .OK, let folder = panel.urls.first else { return }
            let page = Self.last.flatMap { $0.isRead ? $0 : nil } ?? self
            page.use(folder: folder.folderPath)
        }
    }

    // MARK: The sound

    func turnSound() {
        hasSound.toggle()
        core.setCompletionSound(on: hasSound)
    }

    func playSound() { core.playCompletionSound() }

    // MARK: What is sent

    func isSending(_ what: Sending) -> Bool { sends[what] == true }

    func turnSending(_ what: Sending) {
        guard choosing.insert(what).inserted else { return }
        let on = !isSending(what)
        sends[what] = on
        Task {
            // It holds until the app ends even when it can't be saved.
            sendErrors[what] = await core.chooseSending(what: what, on: on)
            choosing.remove(what)
        }
    }

    // MARK: Sessions in other apps

    /// Reads the switches under the one for all, once they have a meaning.
    func readRest() {
        guard showsElsewhere, knowsElsewhere, rest == .unread || rest == .failed else { return }
        rest = .reading
        Task {
            let read = await core.elsewhere()
            rest = read.map { .read(agents: $0.agents, isSeen: $0.isSeen) } ?? .failed
        }
    }

    /// `nil` where it isn't known.
    func isOn(_ of: ElsewhereSwitch) -> Bool? {
        switch (of, rest) {
        case (.all, _): showsElsewhere
        case (.seen, .read(_, let isSeen)): isSeen
        case (.agent(let id), .read(let agents, _)): agents.first { $0.id == id }?.isOn
        default: nil
        }
    }

    private func set(_ of: ElsewhereSwitch, _ on: Bool) {
        switch (of, rest) {
        case (.all, _): showsElsewhere = on
        case (.seen, .read(let agents, _)): rest = .read(agents: agents, isSeen: on)
        case (.agent(let id), .read(let agents, let isSeen)):
            let now = agents.map { $0.id == id ? ElsewhereAgent(id: id, name: $0.name, isOn: on) : $0 }
            rest = .read(agents: now, isSeen: isSeen)
        default: break
        }
    }

    func turn(_ of: ElsewhereSwitch) {
        guard let was = isOn(of), turning.insert(of).inserted else { return }
        set(of, !was)
        Task {
            let now = await core.turnElsewhere(which: of, on: !was)
            turning.remove(of)
            set(of, now ?? was)
            if now == nil {
                elsewhereErrors.insert(of)
            } else {
                elsewhereErrors.remove(of)
                if of == .all { knowsElsewhere = true }
                readRest()
            }
        }
    }
}

extension URL {
    /// Where a folder is. Its address ends in a slash, which is no part of its
    /// name.
    var folderPath: String {
        let path = path(percentEncoded: false)
        return path.count > 1 && path.hasSuffix("/") ? String(path.dropLast()) : path
    }
}

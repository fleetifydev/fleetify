import FleetifyCore
import Foundation
import Observation

/// Where the account is signed in, and what is done about it.
@MainActor
@Observable
final class AccountModel {
    /// One thing that it is signed in on.
    enum Which: Hashable {
        case desktop(String)
        case browser(String)
        case all
    }

    /// What the user is asked about before it is done.
    enum Asked { case signOut, remove }

    /// What a row of the list is at.
    struct Row {
        enum Mode: Equatable {
            case view, rename
            case asks(Asked)
        }

        var mode = Mode.view
        var isBusy = false
        var error: String?
        /// Whether the user opened or closed the list of its sessions.
        var isOpen: Bool?
    }

    /// "December 2026"
    let memberSince: String
    /// `nil` until they are read.
    private(set) var devices: AccountDevices?
    private(set) var hasFailed = false
    private var rows: [Which: Row] = [:]
    /// The account's ID was just copied.
    private(set) var isCopied = false
    @ObservationIgnored private var uncopied: Task<Void, Never>?
    /// How often the list was asked for.
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private let core: Core

    init(core: Core) {
        self.core = core
        let months = DateFormatter()
        months.locale = Locale(identifier: "en_US_POSIX")
        months.dateFormat = "MMMM yyyy"
        memberSince = months.string(from: core.memberSince())
    }

    /// Who is signed in, in full.
    var details: AccountDetails { core.accountDetails() }

    func copy(_ id: String) {
        copyToPasteboard(id)
        isCopied = true
        uncopied?.cancel()
        uncopied = Task { if await rest(1.4) { isCopied = false } }
    }

    // MARK: The list

    /// Lists the devices of the account that is signed in now, and again every
    /// while, until the task that calls this is cancelled.
    func follow() async {
        repeat { await list() } while await rest(30)
    }

    /// What shows is of an account that was left.
    func forget() {
        asked += 1
        devices = nil
        hasFailed = false
        rows = [:]
    }

    private func list() async {
        asked += 1
        let mine = asked
        let read = await core.accountDevices()
        // Something was done since, or is told by a later answer.
        guard mine == asked else { return }
        // What was read before stays.
        hasFailed = read == nil
        guard let read else { return }
        for desktop in read.desktops where !desktop.actions.contains(.remove) {
            let which = Which.desktop(desktop.id)
            // The question has lost its point.
            if rows[which]?.mode == .asks(.remove) { rows[which]?.mode = .view }
        }
        devices = read
    }

    // MARK: What is done with one

    func row(_ which: Which) -> Row { rows[which] ?? Row() }

    func turn(_ which: Which, _ mode: Row.Mode) { rows[which, default: Row()].mode = mode }

    func unfold(_ which: Which, _ isOpen: Bool) { rows[which, default: Row()].isOpen = isOpen }

    func rename(_ desktop: DeviceDesktop, to typed: String) {
        let name = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name != desktop.name else { return turn(.desktop(desktop.id), .view) }
        run(.desktop(desktop.id), .rename(id: desktop.id, name: name))
    }

    /// The user agreed to what they were asked.
    func agree(_ which: Which, _ asked: Asked) {
        switch (which, asked) {
        case (.all, _): run(which, .signOutAll)
        case (.browser(let id), _): run(which, .signOutBrowser(id: id))
        case (.desktop(let id), .signOut): run(which, .signOut(id: id))
        case (.desktop(let id), .remove): run(which, .remove(id: id))
        }
    }

    private func run(_ which: Which, _ deed: DeviceDeed) {
        guard !row(which).isBusy else { return }
        rows[which, default: Row()].isBusy = true
        rows[which]?.error = nil
        Task {
            let failed = await core.changeDevice(deed: deed)
            rows[which]?.isBusy = false
            rows[which]?.error = failed
            if failed == nil { rows[which]?.mode = .view }
            await list()
        }
    }
}

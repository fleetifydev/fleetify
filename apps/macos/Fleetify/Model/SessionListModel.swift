import FleetifyCore
import Observation

/// The session list as a window shows it: a copy of the core's, kept up to date
/// by its changes (docs/native/adr/0004-state-and-threads.md).
@MainActor
@Observable
final class SessionListModel {
    private(set) var entries: [SessionListEntry] = []
    /// The sessions in the list, folded away or not, in its order.
    private(set) var listed: [String] = []
    private(set) var options = SessionListOptions(sortBy: .recent, groupBy: .project, hasFoldedGroups: false)
    /// The backend has answered once. Until then an empty list says nothing.
    private(set) var loaded = false
    /// Why the list may be old, if it may.
    private(set) var trouble: String?

    @ObservationIgnored private var revision: UInt64 = 0

    /// The row of a session, if it is listed.
    func row(_ id: String) -> SessionRow? {
        for case .session(let row) in entries where row.id == id { return row }
        return nil
    }

    /// Follows `list` until the task that calls this is cancelled, or the core
    /// ends.
    func follow(_ list: SessionList) async {
        // Again when an update was missed: a new subscription starts from the
        // whole list.
        while await !followed(list.subscribe()) {}
    }

    /// Carries out `updates`. True when they came to their end, false when one
    /// is missing.
    private func followed(_ updates: SessionListUpdates) async -> Bool {
        await withTaskCancellationHandler {
            while let update = await updates.next() {
                guard apply(update) else { return false }
            }
            return true
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    /// False when `update` isn't the one after what is shown, which then stays
    /// as it is.
    private func apply(_ update: SessionListUpdate) -> Bool {
        switch update {
        case .reset(let rev, let list):
            revision = rev
            entries = list.entries
            listed = list.listed
            options = list.options
            loaded = list.loaded
            trouble = list.trouble
        case .changes(let rev, let changes):
            guard rev == revision + 1 else { return false }
            revision = rev
            for change in changes {
                apply(change)
            }
        }
        return true
    }

    private func apply(_ change: SessionListChange) {
        switch change {
        case .spliced(let at, let removed, let new):
            entries.replaceSubrange(at..<at + removed, with: new)
        case .moved(let from, let to):
            entries.insert(entries.remove(at: from), at: to)
        case .updated(let at, let entry):
            entries[at] = entry
        case .listed(let listed):
            self.listed = listed
        case .options(let options):
            self.options = options
        case .loaded:
            loaded = true
        case .trouble(let message):
            trouble = message
        }
    }
}

/// Why the core isn't running, for people.
func reason(of error: any Error) -> String {
    switch error {
    case CoreError.NotBooted(let reason), CoreError.NoBackend(let reason): reason
    case CoreError.HandedOver: "Fleetify is already running."
    default: String(describing: error)
    }
}

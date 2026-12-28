import AppKit
import FleetifyCore
import Observation

/// The card on which Fleet asks where a new agent is to work
/// (`chat/spawn-form-card.tsx`).
@MainActor
@Observable
final class SpawnModel {
    private(set) var look: SpawnLook
    /// What shows of the server that the agent goes to.
    private(set) var places: RemotePlaces
    /// All of the task that is to be approved shows.
    var showsAll = false
    @ObservationIgnored let core: SpawnCard

    init(core: SpawnCard) {
        self.core = core
        look = core.look()
        places = core.places()
    }

    /// Follows the card until the task that calls this is cancelled.
    func follow() async {
        let updates = core.updates()
        read()
        await withTaskCancellationHandler {
            while await updates.next() { read() }
        } onCancel: {
            updates.close()
        }
    }

    func act(_ act: (SpawnCard) -> Void) {
        act(core)
        read()
    }

    private func read() {
        let (look, places) = (core.look(), core.places())
        if look != self.look { self.look = look }
        if places != self.places { self.places = places }
    }

    /// Has the user pick a folder on this computer.
    func pickHere() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.begin { [weak self] answer in
            guard answer == .OK, let folder = panel.url else { return }
            self?.act { $0.pickFolder(folder: folder.path) }
        }
    }

    func readServers() { Task { await core.readServers() } }
}

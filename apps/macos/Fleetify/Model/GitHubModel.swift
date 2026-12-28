import AppKit
import FleetifyCore
import Observation

/// Where the user signs in to GitHub, for Fleetify and the agents
/// (`integrations/github-connect-dialog.tsx`), while it is open. A sign-in goes on
/// without it.
@MainActor
@Observable
final class GitHubModel: PageForm {
    private(set) var look: GitHubLook
    /// The pictures of the accounts and organizations, by their addresses.
    private(set) var pictures: [String: NSImage] = [:]

    @ObservationIgnored private(set) var core: GitHubSignIn
    @ObservationIgnored private let app: Core
    /// `core` was followed until the window closed.
    @ObservationIgnored private var isOver = false
    @ObservationIgnored private var asked: Set<String> = []
    @ObservationIgnored private let closed: () -> Void

    init(core: Core, closed: @escaping () -> Void) {
        app = core
        self.core = core.github()
        self.closed = closed
        look = self.core.look()
    }

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        if isOver { core = app.github() }
        isOver = true
        let core = core
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            core.close()
        }
    }

    private func catchUp() {
        let next = core.look()
        if next != look { look = next }
    }

    func close() { closed() }

    /// Loads a picture, once.
    func load(_ address: String) {
        guard asked.insert(address).inserted else { return }
        Task { [weak self, app] in
            guard let data = await app.picture(address: address), let picture = readPluginPicture(data) else { return }
            self?.pictures[address] = picture
        }
    }
}

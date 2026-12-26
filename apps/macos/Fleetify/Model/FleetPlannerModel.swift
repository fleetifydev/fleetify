import AppKit
import FleetifyCore
import Observation

/// What Fleet does for the user's goals. It goes on while another page shows,
/// for as long as the app runs.
@MainActor
@Observable
final class FleetPlannerModel {
    /// What the box over Fleet's composer shows.
    private(set) var look: FleetPlanLook

    /// Tells the user what didn't work, and why, wherever they are.
    @ObservationIgnored var tells: (String, String) -> Void = { _, _ in }
    @ObservationIgnored private let app: Core
    @ObservationIgnored private var core: FleetPlanner
    /// How many boxes there are, as another composer's may come before the one
    /// before it goes, and whether the window can be seen.
    @ObservationIgnored private var boxes = 0
    @ObservationIgnored private var isSeen = true

    init(core: Core) {
        app = core
        self.core = core.fleetPlanner()
        look = self.core.look()
    }

    /// There is no goal, and so no box.
    var isIdle: Bool { look.phase == .idle }

    // MARK: Time

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        let core = app.fleetPlanner()
        self.core = core
        askOrRest()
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
        while let trouble = core.trouble() { tells(trouble.title, trouble.why) }
    }

    /// A box is there.
    func came() {
        boxes += 1
        askOrRest()
    }

    func went() {
        boxes -= 1
        askOrRest()
    }

    /// Whether the window can be seen.
    func setSeen(_ isSeen: Bool) {
        self.isSeen = isSeen
        askOrRest()
    }

    /// How far the agents are is asked only while the user can see it.
    private func askOrRest() { core.setShown(isShown: boxes > 0 && isSeen) }

    // MARK: What the user does

    func agree() {
        core.agree()
        catchUp()
    }

    func leaveOut(_ nth: Int) {
        core.leaveOut(nth: UInt32(nth))
        catchUp()
    }

    /// The user is done with the goal, or drops it.
    func close() {
        core.dropGoal()
        catchUp()
    }

    /// Asks for a folder, and has a new agent reach the goal there.
    func runInFolder() {
        guard core.pick() else { return }
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        // The window may have closed and opened again meanwhile.
        panel.begin { [self] answer in
            core.picked(folder: answer == .OK ? panel.urls.first?.folderPath : nil)
            catchUp()
        }
    }
}

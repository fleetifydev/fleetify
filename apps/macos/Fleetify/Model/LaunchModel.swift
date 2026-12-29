import AppKit
import FleetifyCore
import Observation

/// Which screen the app is at (`App.tsx`): the light alone until it is known who
/// is signed in, the sign-in screen, or the app itself for who is.
///
/// What the app shows of a user is made as they sign in, and gone once they are
/// signed out.
@MainActor
@Observable
final class LaunchModel {
    enum Screen: Equatable {
        case splash
        /// With the launch's own motion, or without it after a sign-out.
        case welcome(isLaunch: Bool)
        /// The first set-up, which comes once on a computer.
        case setUp
        case main
    }

    /// How long the first screen waits for the sign-in server.
    private static let answers: TimeInterval = 10
    /// How long the way into the app waits for the agents' models.
    private static let prepares: UInt32 = 8
    /// How long the sign-in screen takes to go.
    static let leaves: TimeInterval = 0.3
    /// How long the light rests over the app, and then fades.
    private static let restsAlone: TimeInterval = 0.35
    static let fades: TimeInterval = 0.8

    static let texts = welcomeTexts()

    private(set) var screen = Screen.splash
    /// The sign-in screen shows, with the launch's own motion or without it. It
    /// still goes while what comes after it is there.
    private(set) var welcome: Bool?
    private(set) var setUp: SetUpModel?
    /// The app of who is signed in, from the moment they are.
    private(set) var app: AppModel?
    /// The window is as large as the app needs it, not as the screens before it.
    private(set) var isLarge: Bool
    /// A sign-in is under way, or the way into the app.
    private(set) var isBusy = false
    /// Why the last sign-in didn't work.
    private(set) var error: String?
    /// The sign-in screen goes.
    private(set) var isLeaving = false
    /// The light is there: behind the first screens, and for a while over the app.
    private(set) var hasLight = true
    /// The keychain didn't take the sign-in, and the user hasn't read that yet.
    private(set) var isNotKept = false
    /// How the app's own updates stand.
    private(set) var updates: AppUpdatesLook

    let core: FleetifyCore.Launch
    /// Opens the window, or brings the open one to the front. The first view sets
    /// it, and it holds after the window was closed.
    @ObservationIgnored var openWindow: (() -> Void)?
    /// How long the light still rests. The set-up is out of view a while before
    /// its lockup is in the middle.
    var rests: TimeInterval {
        app?.wayIn == nil ? Self.restsAlone : max(0, Self.restsAlone - (SetUpView.centres - Self.leaves))
    }

    @ObservationIgnored private let updater: AppUpdates
    @ObservationIgnored private var starting: Task<Void, Never>?
    @ObservationIgnored private var entering: Task<Void, Never>?

    init(core: FleetifyCore.Launch) {
        self.core = core
        isLarge = core.isKnown()
        let updater = core.updates()
        self.updater = updater
        updates = updater.look()
    }

    /// Finds out who is signed in, and follows the sign-in from then on.
    func start() {
        show(theme: core.theme())
        Task {
            while let event = await core.nextEvent() {
                switch event {
                case .signedOut: signedOut()
                case .notKept: isNotKept = true
                }
            }
        }
        Task {
            while await core.nextStart() { comeForward() }
        }
        Task {
            while let look = await updater.next() {
                updates = look
                // The core starts the new version as the last thing.
                if look.isLeaving { NSApplication.shared.terminate(nil) }
            }
        }
        starting = Task {
            let waits = Task {
                // The user may sign in meanwhile.
                if await rest(Self.answers) { welcome(isLaunch: true) }
            }
            let found = await core.findOut()
            waits.cancel()
            guard !Task.isCancelled else { return }
            switch found {
            case .somebody: enter()
            case .nobody: welcome(isLaunch: true)
            case .stopped: break
            }
        }
    }

    /// Shows the window to who started the app again.
    private func comeForward() {
        NSApplication.shared.activate(ignoringOtherApps: true)
        for window in NSApplication.shared.windows where window.isMiniaturized { window.deminiaturize(nil) }
        openWindow?()
    }

    // MARK: Signing in and out

    func signIn() {
        guard !isBusy else { return }
        starting?.cancel()
        isBusy = true
        error = nil
        Task {
            switch await core.signIn() {
            case .done: enter()
            case .failed(let why):
                error = why
                isBusy = false
            }
        }
    }

    /// The core tells once it is done.
    func signOut() { core.signOut() }

    private func enter() {
        isBusy = true
        error = nil
        let core = core.enter()
        let app = AppModel(core: core)
        app.launch = self
        self.app = app
        if let setUp = core.firstSetUp() { return begin(SetUpModel(core: setUp, app: app)) }
        entering = Task {
            await core.prepared(seconds: Self.prepares)
            guard !Task.isCancelled else { return }
            if case .welcome = screen, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
                isLeaving = true
                guard await rest(Self.leaves) else { return }
            }
            await open(app)
        }
    }

    /// Shows the first set-up, which comes in while the sign-in screen goes.
    private func begin(_ setUp: SetUpModel) {
        self.setUp = setUp
        isLeaving = welcome != nil
        isLarge = false
        screen = .setUp
        entering = Task {
            guard await rest(Self.leaves) else { return }
            (welcome, isLeaving, isBusy) = (nil, false, false)
        }
    }

    /// The user is through the set-up: opens the app once that is out of view.
    func enterFleet(reduceMotion: Bool) {
        guard let setUp, let app, setUp.finish() else { return }
        entering?.cancel()
        entering = Task {
            if !reduceMotion {
                guard await rest(SetUpView.centres) else { return }
                let way = WayIn()
                app.wayIn = way
                Task {
                    await way.go()
                    app.wayIn = nil
                }
            }
            setUp.end()
            self.setUp = nil
            await open(app)
        }
    }

    /// Shows the app, in a window of its size.
    private func open(_ app: AppModel) async {
        let rests = rests
        app.askAboutSync()
        isLarge = true
        screen = .main
        (welcome, isLeaving, isBusy) = (nil, false, false)
        guard await rest(rests + Self.fades) else { return }
        hasLight = false
    }

    private func signedOut() {
        isNotKept = false
        // The start hears of it itself, and a sign-in that is under way goes on.
        guard app != nil else { return }
        entering?.cancel()
        app = nil
        setUp?.end()
        setUp = nil
        core.leave()
        isBusy = false
        isLeaving = false
        error = nil
        welcome(isLaunch: false)
    }

    private func welcome(isLaunch: Bool) {
        if case .welcome = screen { return }
        hasLight = true
        isLarge = false
        screen = .welcome(isLaunch: isLaunch)
        welcome = isLaunch
    }

    func readNotKept() { isNotKept = false }

    // MARK: The app's updates

    func checkForUpdates() { updater.check() }
    /// Puts the update in that is ready, and starts the app anew.
    func restartToUpdate() { updater.restart() }
    func putOffUpdate() { updater.putOff() }

    // MARK: How it looks

    /// Gives every window the theme. Without one of its own, the app looks as the
    /// system does.
    func show(theme: ThemeMode) {
        NSApplication.shared.appearance =
            switch theme {
            case .system: nil
            case .light: NSAppearance(named: .aqua)
            case .dark: NSAppearance(named: .darkAqua)
            }
    }
}

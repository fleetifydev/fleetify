import FleetifyCore
import SwiftUI

/// Fleetify's app for macOS (docs/native/README.md): one window, with the screens
/// before the app and then the app of who is signed in. Its pages come one by one
/// (docs/native/SCREENS.md).
struct FleetifyApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Fleetify", id: MainWindow.id) {
            switch delegate.launch {
            case .success(let launch):
                LaunchView(launch: launch)
            case .failure(let error):
                Text("Fleetify couldn't start: \(reason(of: error))")
                    .padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: MainWindow.size.width, height: MainWindow.size.height)
    }
}

/// Owns the core: it starts before the first window and ends after the last.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let launch = Result { LaunchModel(core: try boot(locale: Locale.preferredLanguages.first ?? "en-US")) }

    func applicationWillFinishLaunching(_: Notification) {
        // The one that runs shows itself.
        if case .failure(CoreError.HandedOver) = launch { exit(0) }
        (try? launch.get())?.start()
    }

    /// The settings or a model for dictation may have changed meanwhile, and so
    /// may the branches.
    func applicationDidBecomeActive(_: Notification) {
        (try? launch.get())?.app?.composer?.act {
            $0.lookAtVoice()
            $0.lookAtBranches()
        }
    }

    /// The app stays in the Dock, which opens the window again, unless the
    /// settings say otherwise.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        guard let launch = try? launch.get() else { return true }
        return !launch.core.keepsRunning()
    }

    /// Lets the core end first, for 10 s at most: a process that ends without
    /// that counts as crashed.
    func applicationShouldTerminate(_ application: NSApplication) -> NSApplication.TerminateReply {
        guard let core = try? launch.get().core else { return .terminateNow }
        DispatchQueue.global(qos: .userInitiated).async {
            core.shutdown()
            DispatchQueue.main.async {
                application.reply(toApplicationShouldTerminate: true)
            }
        }
        return .terminateLater
    }
}

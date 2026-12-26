import FleetifyCore
import SwiftUI

/// Fleetify's app for macOS (docs/native/README.md): the window with the
/// sidebar. The pages beside it come one by one (docs/native/SCREENS.md).
struct FleetifyApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Fleetify", id: "main") {
            switch delegate.model {
            case .success(let model):
                Shell(model: model)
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
    let model = Result { AppModel(core: try boot(locale: Locale.preferredLanguages.first ?? "en-US")) }

    func applicationWillFinishLaunching(_: Notification) {
        (try? model.get())?.applyTheme()
    }

    /// The settings or a model for dictation may have changed meanwhile.
    func applicationDidBecomeActive(_: Notification) {
        (try? model.get())?.chat?.composer.act { $0.lookAtVoice() }
    }

    /// The app stays in the Dock, which opens the window again, unless the
    /// settings say otherwise.
    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        guard let model = try? model.get() else { return true }
        return !model.core.keepsRunning()
    }

    /// Lets the core end first, for 10 s at most: a process that ends without
    /// that counts as crashed.
    func applicationShouldTerminate(_ application: NSApplication) -> NSApplication.TerminateReply {
        guard let core = try? model.get().core else { return .terminateNow }
        DispatchQueue.global(qos: .userInitiated).async {
            core.shutdown()
            DispatchQueue.main.async {
                application.reply(toApplicationShouldTerminate: true)
            }
        }
        return .terminateLater
    }
}

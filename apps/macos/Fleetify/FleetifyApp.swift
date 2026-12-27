import FleetifyCore
import SwiftUI

/// Fleetify's app for macOS (docs/native/README.md). For now a skeleton: it
/// boots the core in this process and shows the live session list in a window
/// that has none of the app's screens yet.
struct FleetifyApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("Fleetify", id: "main") {
            switch delegate.core {
            case .success(let core):
                SessionTitles(core: core)
            case .failure(let error):
                Text("Fleetify couldn't start: \(reason(of: error))")
                    .padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        // `MAIN_SIZE` in ui/src/App.tsx.
        .defaultSize(width: 1500, height: 960)
    }
}

/// Owns the core: it starts before the first window and ends after the last.
@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let core = Result { try boot(locale: Locale.preferredLanguages.first ?? "en-US") }

    func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool {
        true
    }

    /// Lets the core end first, for 10 s at most: a process that ends without
    /// that counts as crashed.
    func applicationShouldTerminate(_ application: NSApplication) -> NSApplication.TerminateReply {
        guard let core = try? core.get() else { return .terminateNow }
        DispatchQueue.global(qos: .userInitiated).async {
            core.shutdown()
            DispatchQueue.main.async {
                application.reply(toApplicationShouldTerminate: true)
            }
        }
        return .terminateLater
    }
}

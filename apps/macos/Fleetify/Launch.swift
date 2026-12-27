import FleetifyCore
import SwiftUI

@main
enum Launch {
    @MainActor
    static func main() {
        // First of all: it sets environment variables, which is only safe while
        // nothing else runs. ssh also starts this program again to ask for a
        // password; the running app has answered, and there is nothing to show.
        if let exitCode = prepareProcess() {
            exit(exitCode)
        }
        // Letters as thin as today's, which the design's CSS asks for
        // (`-webkit-font-smoothing: antialiased`): macOS draws them bolder. It is
        // read from the app's own settings.
        UserDefaults.standard.set(0, forKey: "AppleFontSmoothing")
        // Nothing is kept of the windows of the last run, which this one doesn't
        // bring back (`MainWindowView`). After a run that was killed, macOS would
        // else take it that there were none, and open none.
        UserDefaults.standard.set(true, forKey: "ApplePersistenceIgnoreState")
        FleetifyApp.main()
    }
}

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
        FleetifyApp.main()
    }
}

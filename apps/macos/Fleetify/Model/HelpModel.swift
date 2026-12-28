import FleetifyCore
import Observation

/// What `/help` lists, and which part of it shows.
@MainActor
@Observable
final class HelpModel: PageForm {
    enum Tab: String, CaseIterable {
        case shortcuts = "Keyboard Shortcuts"
        case fleet = "Fleet Commands"
        case session = "Session Commands"
    }

    var tab = Tab.shortcuts
    let help: Help

    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private var isOpen = true

    init(help: Help, closed: @escaping () -> Void) {
        (self.help, self.closed) = (help, closed)
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        closed()
    }
}

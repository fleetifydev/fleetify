import AppKit
import FleetifyCore
import Observation

/// A terminal: a program's screen, for as long as the program is wanted.
@MainActor
@Observable
final class TerminalModel {
    /// What it is opened in.
    struct Start {
        let size: TerminalSize
        let isDark: Bool
        /// The colour of the surface that it is on.
        let ground: UInt32
    }

    /// Counts what changed on the screen.
    private(set) var changes = 0
    /// Once it is known how much fits.
    @ObservationIgnored private(set) var screen: TerminalScreen?
    @ObservationIgnored private var open: ((Start) -> TerminalScreen?)?
    @ObservationIgnored private var follows: Task<Void, Never>?
    /// Is told once of the code that the program ended with.
    @ObservationIgnored private var ended: ((Int64?) -> Void)?

    /// The smallest that a program starts with.
    private static let least = TerminalSize(columns: 20, rows: 5)

    init(open: @escaping (Start) -> TerminalScreen?, ended: @escaping (Int64?) -> Void = { _ in }) {
        self.open = open
        self.ended = ended
    }

    /// Takes the room that it has, and starts the program once it has some.
    func fit(_ size: TerminalSize, isDark: Bool, ground: UInt32) {
        if let screen { return screen.resize(size: size) }
        guard let open else { return }
        self.open = nil
        let first = TerminalSize(
            columns: max(size.columns, Self.least.columns), rows: max(size.rows, Self.least.rows)
        )
        // Nothing where it would work is there any more.
        guard let screen = open(Start(size: first, isDark: isDark, ground: ground)) else { return }
        self.screen = screen
        follows = Task { [weak self] in
            while await screen.next() { self?.changed(screen) }
        }
    }

    private func changed(_ screen: TerminalScreen) {
        changes += 1
        guard let ended, let end = screen.ended() else { return }
        self.ended = nil
        ended(end.code)
    }

    /// Ends the program.
    func close() {
        open = nil
        ended = nil
        screen?.close()
        follows?.cancel()
    }
}

/// A terminal on a server, over the window.
@MainActor
final class ServerTerminalModel: PageForm {
    let title: String
    let terminal: TerminalModel
    private var closed: (@MainActor () -> Void)?

    init(
        core: Core, id: String, name: String, job: TerminalJob, ended: @escaping @MainActor (Int64?) -> Void,
        closed: @escaping @MainActor () -> Void
    ) {
        title = terminalTitle(job: job, server: name)
        terminal = TerminalModel(
            open: { start in
                core.serverTerminal(
                    id: id, name: name, job: job, size: start.size, isDark: start.isDark, ground: start.ground
                )
            },
            ended: ended
        )
        self.closed = closed
    }

    func close() {
        guard let closed else { return }
        self.closed = nil
        terminal.close()
        closed()
    }

    /// Whether a key does nothing while the terminal is open. Every key is the
    /// terminal's, Escape among them, but what macOS has for each app.
    func swallows(_ key: String, _ held: NSEvent.ModifierFlags) -> Bool {
        held.contains(.command) && !["a", "c", "k", "v", "h", "m", "q"].contains(key)
    }
}

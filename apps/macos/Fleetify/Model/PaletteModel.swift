import FleetifyCore
import Observation

/// The command palette while it is open (`command-palette.tsx`).
@MainActor
@Observable
final class PaletteModel {
    /// The session that a task is written for.
    struct Task: Equatable {
        let id: String
        let name: String
    }

    var query = "" {
        didSet {
            guard query != oldValue else { return }
            core.find(query: query)
            catchUp()
            reveals += 1
        }
    }
    private(set) var look: PaletteLook
    private(set) var task: Task?
    /// What is written for it.
    var written = ""
    /// Goes up each time that the picked row is to be brought in sight.
    private(set) var reveals = 0

    @ObservationIgnored let core: Palette
    /// Does what was picked, once it is closed.
    @ObservationIgnored private let does: (PaletteDoes) -> Void

    init(core: Core, does: @escaping (PaletteDoes) -> Void) {
        self.does = does
        let palette = core.palette()
        self.core = palette
        look = palette.look()
    }

    /// Goes on until the task that calls this is cancelled.
    func follow() async {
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

    // MARK: The keyboard and the pointer

    func step(down: Bool) {
        guard task == nil else { return }
        core.step(down: down)
        catchUp()
        reveals += 1
    }

    func point(at row: PaletteRow) {
        guard task == nil, look.lit != row.id else { return }
        core.pointAt(id: row.id)
        catchUp()
    }

    func enter() {
        if task != nil { return send() }
        let rows = look.sections.flatMap(\.rows)
        if let row = rows.first(where: { $0.id == look.lit }) { run(row) }
    }

    func run(_ row: PaletteRow) {
        guard case .task(let id) = row.does else { return does(row.does) }
        // The session may be gone since the row was drawn.
        guard let name = core.name(session: id) else { return }
        written = ""
        task = Task(id: id, name: name)
    }

    // MARK: A task

    var canSend: Bool { !trimmed(written).isEmpty }

    func send() {
        guard let task, canSend else { return }
        core.send(session: task.id, text: trimmed(written))
        does(.task(id: task.id))
    }

    /// Goes back to the list. False where that shows already.
    func leaveTask() -> Bool {
        defer { task = nil }
        return task != nil
    }
}

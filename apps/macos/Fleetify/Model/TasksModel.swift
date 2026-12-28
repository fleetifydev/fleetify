import FleetifyCore
import Observation

/// What goes on beside a chat (`workspace/panes/tasks-pane.tsx`), while it
/// shows.
@MainActor
@Observable
final class TasksModel {
    let session: String
    private(set) var now: SideTasks
    /// The cards that were opened, by their tasks.
    private(set) var cards: [String: OpenedTask] = [:]
    var showsFinished = true
    /// How many of those show at most.
    private(set) var most = Int(tasksShown())
    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let scroll = PageScroll(startsAtEnd: false)
    @ObservationIgnored private let core: TaskList

    init(core: Core, session: String) {
        self.session = session
        let own = core.taskList(sessionId: session)
        self.core = own
        now = own.now()
        texts.scroll = { [weak self] in self?.scroll.move(by: $0) }
        texts.order = { [weak self] in self?.order() ?? [:] }
    }

    private func order() -> [String: Int] {
        let parts = (now.running + now.finished).map(\.key)
        return Dictionary(zip(parts, 0...)) { first, _ in first }
    }

    /// Goes on until the task that calls this is cancelled, as when the view
    /// closes.
    func follow() async {
        let core = core
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            core.close()
        }
    }

    private func catchUp() {
        let next = core.now()
        if next != now { now = next }
    }

    func stop() { core.stop() }

    func clearFinished() { core.clearFinished() }

    func showMore() { most += Int(tasksShown()) }

    func isOpen(_ task: SideTask) -> Bool { cards[task.key]?.isOpen == true }

    func turn(_ task: SideTask) {
        if let card = cards[task.key] { card.isOpen.toggle() } else { cards[task.key] = OpenedTask() }
    }

    /// Reads what a command writes into `file`, again and again while it
    /// `isRunning`.
    func read(_ file: String, into card: OpenedTask, isRunning: Bool) async {
        while !Task.isCancelled {
            let output = await core.output(file: file)
            guard !Task.isCancelled else { return }
            card.hear(output)
            guard isRunning else { return }
            try? await Task.sleep(for: .seconds(taskOutputPause()))
        }
    }
}

/// A card that was opened.
@MainActor
@Observable
final class OpenedTask {
    var isOpen = true
    /// What the command wrote. Nothing before it is read, and once its file is
    /// gone.
    private(set) var output: TaskOutput?
    private(set) var isRead = false
    @ObservationIgnored let scroll = PageScroll()

    func hear(_ output: TaskOutput?) {
        isRead = true
        guard output != self.output else { return }
        self.output = output
        if !scroll.isAway { scroll.goToEnd() }
    }
}

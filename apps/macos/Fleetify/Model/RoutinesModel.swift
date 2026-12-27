import AppKit
import FleetifyCore
import Observation

/// What the start of the routines' page shows.
enum RoutinesTab: String, CaseIterable {
    case active = "Active"
    case runs = "All runs"
    case templates = "Templates"
    case logs = "Logs"
}

/// What the menu of a routine's card does.
enum RoutineAct: String, CaseIterable {
    case edit = "Edit"
    case delete = "Delete"
}

/// The page of the routines (`workflows/WorkflowsPage.tsx`), while the user is on
/// it. They run without it.
@MainActor
@Observable
final class RoutinesModel {
    private(set) var look: RoutinesLook
    private(set) var tab = RoutinesTab.active
    /// What the routines are looked for by. It stays while its field is closed.
    var query = "" {
        didSet { if query != oldValue { catchUp() } }
    }
    private(set) var isSearching = false
    private(set) var place = Place.start {
        didSet { visits += 1 }
    }
    /// The routine whose page is open, while there is one.
    private(set) var routine: RoutineLook?
    /// Goes up each time that the page starts at its top again.
    private(set) var visits = 0
    /// What is asked over the page.
    private(set) var question: Dialog?
    /// The row of the open menu that the keyboard is on.
    private(set) var lit: RoutineAct?
    /// What a routine can start from.
    let templates: [RoutineTemplate]

    /// Where the user is on it.
    enum Place {
        case start
        case routine(String)
        case run(RoutineRunModel)
        case form(RoutineFormModel)
    }

    @ObservationIgnored private let app: Core
    @ObservationIgnored private(set) var core: RoutineBook
    /// `core` was followed until the window closed.
    @ObservationIgnored private var isOver = false

    init(core: Core) {
        app = core
        let book = core.routines()
        self.core = book
        look = book.look(query: "")
        templates = book.templates()
    }

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        if isOver { core = app.routines() }
        isOver = true
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.hear() }
            group.addTask { await self.tellTime() }
        }
    }

    private func hear() async {
        let core = core
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            core.close()
        }
    }

    /// It says how long ago things were, and in how long they are.
    private func tellTime() async {
        while (try? await Task.sleep(for: .seconds(30))) != nil {
            catchUp()
            if case .run(let run) = place { run.catchUp() }
        }
    }

    private func catchUp() {
        let next = core.look(query: query)
        if next != look { look = next }
        if case .routine(let id) = place {
            let next = core.routine(id: id)
            if next != routine { routine = next }
        }
    }

    // MARK: Where the user is on it

    func show(_ tab: RoutinesTab) { self.tab = tab }

    func browseTemplates() {
        tab = .templates
        visits += 1
    }

    func turnSearch() { isSearching.toggle() }

    func open(_ id: String) {
        routine = core.routine(id: id)
        place = .routine(id)
    }

    func open(run id: String) {
        place = .run(RoutineRunModel(id: id, core: app))
    }

    func goToStart() {
        place = .start
        routine = nil
    }

    /// The form, while it is open.
    var form: RoutineFormModel? { if case .form(let form) = place { form } else { nil } }

    /// Opens the form that makes a routine or changes one. What it starts from may
    /// be gone meanwhile.
    func write(_ start: RoutineStart) {
        guard let form = core.write(start: start) else { return }
        routine = nil
        place = .form(RoutineFormModel(core: form))
    }

    /// Goes from the form to the routine that it changes, or to the list.
    func leaveForm() {
        guard let form else { return }
        if let id = form.id { open(id) } else { goToStart() }
    }

    func saveForm() {
        if form?.save() == true { leaveForm() }
    }

    // MARK: What is done

    func ask(toDelete id: String, _ name: String) {
        // Return and Escape are the question's, also where a field had them.
        NSApplication.shared.keyWindow?.makeFirstResponder(nil)
        question = Dialog(
            title: "Delete \"\(name)\"?", message: "Its run history will also be removed. This can't be undone.",
            agree: "Delete", isDestructive: true
        ) { [weak self] _ in
            guard let self else { return }
            core.delete(id: id)
            if case .routine(id) = place { goToStart() }
        }
    }

    func answer(agrees: Bool) {
        guard let question else { return }
        self.question = nil
        if agrees, question.focus != .cancel { question.answer("") }
    }

    // MARK: The keyboard in its menu

    func menuOpened() { lit = nil }

    /// Goes to the other of its two rows.
    func moveInMenu(back: Bool) {
        lit = lit.map { $0 == .edit ? .delete : .edit } ?? (back ? .delete : .edit)
    }
}

/// What became of one run (`RunDetailView`), while its page is open.
@MainActor
@Observable
final class RoutineRunModel {
    private(set) var look: RoutineRunLook
    /// The groups of tools whose lines show.
    private var opened: Set<String> = []

    @ObservationIgnored private let id: String
    @ObservationIgnored private let app: Core
    @ObservationIgnored private var core: RoutineRunPage
    @ObservationIgnored private var isOver = false

    init(id: String, core: Core) {
        self.id = id
        app = core
        let page = core.routineRun(id: id)
        self.core = page
        look = page.look()
    }

    /// As that of the page it is on.
    func follow() async {
        if isOver { core = app.routineRun(id: id) }
        isOver = true
        let core = core
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            core.close()
        }
    }

    func catchUp() {
        let next = core.look()
        if next != look { look = next }
    }

    func stop() { core.stop() }

    func isOpen(_ tools: String) -> Bool { opened.contains(tools) }

    func turn(_ tools: String) {
        if opened.remove(tools) == nil { opened.insert(tools) }
    }
}

extension AppModel {
    /// Closes the menu of a routine and does what was picked in it.
    func act(_ act: RoutineAct, onRoutine id: String) {
        closeMenu()
        switch act {
        case .edit: routines?.write(.saved(id: id))
        case .delete:
            // It may be gone since the menu opened.
            guard let routine = routines?.core.routine(id: id) else { return }
            routines?.ask(toDelete: id, routine.card.name)
        }
    }
}

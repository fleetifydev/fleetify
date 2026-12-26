import AppKit
import FleetifyCore
import Observation

/// The form that makes a routine or changes one (`NewRoutineForm`).
@MainActor
@Observable
final class RoutineFormModel {
    /// What became of having the instructions written better.
    enum Enhanced: Equatable {
        case no, underway
        /// They are, instead of these.
        case instead(String)
        case says(String)
    }

    /// The ID of the routine that it changes, and that one's name.
    let id: String?
    let was: String?

    var name: String { didSet { catchUp() } }
    var about: String { didSet { catchUp() } }
    var folder: String {
        didSet {
            guard folder != oldValue else { return }
            suggests = true
            catchUp()
        }
    }
    private(set) var instructions: String { didSet { catchUp() } }
    /// What sessions are looked for by.
    var query = "" { didSet { catchUp() } }

    private(set) var look: RoutineFormLook
    private(set) var time: [RoutineTimeLook]
    private(set) var enhanced = Enhanced.no
    /// How often the instructions were written by something else than their field,
    /// which is made anew then.
    private(set) var written = 0
    /// The folders that fit are to show under the field.
    private var suggests = false
    /// The ready-made agents show.
    private(set) var showsPersonas = false
    /// The mode that the keyboard is on in their menu.
    private(set) var lit: Int?
    /// The field of the instructions has the keyboard.
    @ObservationIgnored var writesInstructions = false
    /// What the picker of its model shows.
    let picking: ModelPicking

    @ObservationIgnored private let core: RoutineForm
    /// The system's window is open.
    @ObservationIgnored private var isPicking = false
    @ObservationIgnored private var fades: Task<Void, Never>?

    init(core: RoutineForm) {
        self.core = core
        id = core.changesId()
        was = core.changesName()
        picking = ModelPicking(of: core)
        let typed = core.typed()
        name = typed.name
        about = typed.about
        folder = typed.folder
        instructions = typed.instructions
        look = core.look(typed: typed)
        time = core.time()
        picking.picked = { [weak self] in self?.catchUp() }
    }

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        let changes = core.changes()
        await withTaskCancellationHandler {
            repeat { catchUp() } while await changes.next()
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            changes.close()
        }
    }

    private var typed: RoutineTyped {
        RoutineTyped(name: name, about: about, instructions: instructions, folder: folder, query: query)
    }

    private func catchUp() {
        let next = core.look(typed: typed)
        if next != look { look = next }
        picking.read()
    }

    // MARK: The instructions

    /// Them, for a field that can be closed.
    var openInstructions: String? {
        get { instructions }
        set { instructions = newValue ?? "" }
    }

    private func write(_ text: String) {
        instructions = text
        written += 1
    }

    var canEnhance: Bool { look.hasEnhancer && !trimmed(instructions).isEmpty && enhanced != .underway }

    /// Has an agent write them better.
    func enhance() {
        guard canEnhance else { return }
        let text = trimmed(instructions)
        fades?.cancel()
        enhanced = .underway
        Task {
            let written = await core.enhance(text: text)
            switch written {
            // What the user wrote meanwhile would be lost.
            case .better where trimmed(instructions) != text: say(.says("Text changed, try again"))
            case .better(let better):
                write(better)
                say(.instead(text))
            case .says(let says): say(.says(says))
            }
        }
    }

    func undoEnhance() {
        guard case .instead(let text) = enhanced else { return }
        fades?.cancel()
        enhanced = .no
        write(text)
    }

    /// Says for a while what became of it.
    private func say(_ what: Enhanced) {
        enhanced = what
        fades = Task {
            guard (try? await Task.sleep(for: .seconds(6))) != nil else { return }
            enhanced = .no
        }
    }

    // MARK: The folder

    var showsFolders: Bool { suggests && !look.folders.isEmpty }

    func folderFocused(_ isFocused: Bool) { suggests = isFocused }

    func closeFolders() { suggests = false }

    func take(folder: String) {
        self.folder = folder
        suggests = false
    }

    /// Asks for one in the system's window.
    func browse() {
        guard !isPicking else { return }
        isPicking = true
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.begin { [weak self] answer in
            self?.isPicking = false
            guard answer == .OK, let url = panel.urls.first else { return }
            self?.take(folder: url.folderPath)
        }
    }

    // MARK: What is picked

    private func act(_ what: (RoutineForm) -> Void) {
        what(core)
        catchUp()
    }

    func set(resumes: Bool) { act { $0.setResumes(resumes: resumes) } }
    func resume(_ session: String) { act { $0.resume(session: session) } }
    func set(when: RoutineWhen) { act { $0.setWhen(when: when) } }
    func turnWorktree() { act { $0.useWorktree(uses: !look.usesWorktree) } }
    func turn(persona: String) { act { $0.turnPersona(id: persona) } }
    func turnPersonas() { showsPersonas.toggle() }

    /// False where the settings don't allow it.
    func set(mode: String) -> Bool {
        let isSet = core.setMode(id: mode)
        catchUp()
        return isSet
    }

    func modesOpened() { lit = nil }

    /// Goes to the next mode in their menu, or `back` to the one before.
    func moveInModes(back: Bool) {
        let count = look.modes.count
        guard count > 0 else { return }
        guard let lit else { return lit = back ? count - 1 : 0 }
        self.lit = (lit + (back ? count - 1 : 1)) % count
    }

    /// Hears a key in a part of the time, and says where the keyboard goes then.
    /// `nil` for a key that means nothing there.
    func press(_ key: String, in part: RoutineTimePart) -> RoutineTimeKey? {
        guard let typed = core.press(part: part, key: key) else { return nil }
        time = core.time()
        return typed
    }

    /// False while something is missing.
    func save() -> Bool { core.save(typed: typed) }
}

extension AppModel {
    /// Closes the menu and picks a mode in it. One that the settings don't allow
    /// leads there.
    func pick(_ mode: RoutineMode, for form: RoutineFormModel) {
        closeMenu()
        if !form.set(mode: mode.id) { openSettings(pointsAtBypass: true) }
    }
}

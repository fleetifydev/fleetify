import AppKit
import FleetifyCore
import Observation

/// The library while it takes the window (`library-page.tsx`).
@MainActor
@Observable
final class LibraryModel {
    private(set) var look: LibraryLook
    /// The section that shows.
    private(set) var section = LibrarySection.prompts
    /// What the items of a section are looked for by. It stays while the user
    /// goes from one list to another.
    var query = "" {
        didSet { if query != oldValue { lookUp() } }
    }
    /// The items of the section that `query` finds, or the plugins that bring
    /// something to it.
    private(set) var rows: [LibraryRow] = []
    private(set) var plugins: [LibraryPlugin] = []
    /// What is written over it.
    private(set) var form: LibraryFormModel?
    /// The row of the open menu that the keyboard is on.
    private(set) var lit: Int?

    @ObservationIgnored private let app: Core
    @ObservationIgnored private var core: Library
    /// `core` was followed until the window closed.
    @ObservationIgnored private var isOver = false
    /// Tells the user what didn't work, and why.
    @ObservationIgnored private let tell: (String, String) -> Void

    init(core: Core, tell: @escaping (String, String) -> Void) {
        app = core
        self.core = core.library()
        self.tell = tell
        look = self.core.look()
        lookUp()
    }

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        if isOver { core = app.library() }
        isOver = true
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
        lookUp()
    }

    private func lookUp() {
        let rows = part.kind.map { core.items(kind: $0, query: query) } ?? []
        if rows != self.rows { self.rows = rows }
        let plugins = part.kind == nil ? core.plugins(section: section) : []
        if plugins != self.plugins { self.plugins = plugins }
    }

    /// What there is to say of the section that shows.
    var part: LibraryPart { look.parts.first { $0.section == section } ?? look.parts[0] }

    func show(_ section: LibrarySection) {
        self.section = section
        if part.kind == nil { query = "" }
        lookUp()
    }

    // MARK: Its items

    /// Opens the form of something new.
    func write(_ kind: LibraryKind) { open(core.write(kind: kind)) }

    private func open(_ writing: LibraryWriting) {
        form = LibraryFormModel(core: writing, tell: tell) { [weak self] in self?.form = nil }
    }

    func act(_ act: LibraryAct, on row: LibraryRow) {
        let path = row.path ?? ""
        switch act {
        case .reveal: Task { say("Couldn't open the file's location", await core.showFile(path: path)) }
        case .open: Task { say("Couldn't open the file", await core.openFile(path: path)) }
        case .copy: copyToPasteboard(path)
        // It may be gone since the menu opened.
        case .edit: if let writing = core.edit(id: row.id) { open(writing) }
        case .delete: break
        }
    }

    func delete(_ row: LibraryRow) {
        Task { say("Couldn't delete “\(row.name)”", await core.delete(id: row.id)) }
    }

    private func say(_ title: String, _ why: String?) {
        if let why { tell(title, why) }
    }

    // MARK: The keyboard in its menus

    func menuOpened() { lit = nil }

    /// Goes to the next of `count` rows, or `back` to the one before.
    func moveInMenu(of count: Int, back: Bool) {
        guard count > 0 else { return }
        guard let lit else { return lit = back ? count - 1 : 0 }
        self.lit = (lit + (back ? count - 1 : 1)) % count
    }
}

/// What can be done with an item.
enum LibraryAct: String, CaseIterable {
    case reveal = "Open file location"
    case open = "Open raw file"
    case copy = "Copy path"
    case edit = "Edit"
    case delete = "Delete"

    var icon: Glyph {
        switch self {
        case .reveal: .folderOpen
        case .open: .fileText
        case .copy: .copy
        case .edit: .pencil
        case .delete: .trash
        }
    }

    /// Those for `row`: with its file, if it has one, and with itself, if it is
    /// the user's.
    static func all(for row: LibraryRow) -> [LibraryAct] {
        (row.path == nil ? [] : [.reveal, .open, .copy]) + (row.isEditable ? [.edit, .delete] : [])
    }
}

/// What a prompt, a skill, a subagent, a template, a rule or a hook is written
/// with (`library/create-item-dialog.tsx`, `rule-form.tsx`, `hook-form.tsx`).
@MainActor
@Observable
final class LibraryFormModel: PageForm {
    static let limits = libraryLimits()

    let kind: LibraryKind
    let isNew: Bool
    /// An agent decides by its description when to use it.
    let needsAbout: Bool
    /// The file that a saved hook has.
    let savedFile: String?
    /// The agents that it can be for.
    let offered: [LibraryAgent]

    var name: String {
        didSet {
            if follows { slug = librarySlug(name: name) }
            filledIn()
        }
    }
    var slug: String {
        didSet {
            // It is made of the name until the user writes one.
            follows = follows && slug == librarySlug(name: name)
            filledIn()
        }
    }
    var about: String { didSet { filledIn() } }
    private(set) var agents: [String] { didSet { filledIn() } }
    var body: String { didSet { filledIn() } }
    var scope: LibraryScope { didSet { filledIn() } }
    private(set) var folder: String { didSet { filledIn() } }
    var format: LibraryFormat { didSet { filledIn() } }
    var globs: String { didSet { filledIn() } }
    private var trigger: String { didSet { filledIn() } }
    var matcher: String { didSet { filledIn() } }
    var command: String { didSet { filledIn() } }
    var timeout: String { didSet { filledIn() } }
    private(set) var events: [String] { didSet { filledIn() } }

    /// What there is to say of it as it is filled in.
    private(set) var look: LibraryFormLook
    /// What a hook of its agent can run at.
    let triggers: Choices
    /// How often the body was written by something else than its field, which is
    /// made anew then.
    private(set) var written = 0

    private(set) var error: String?
    private(set) var isSaving = false
    @ObservationIgnored private var follows: Bool
    /// The system's window is open.
    @ObservationIgnored private var isPicking = false
    @ObservationIgnored private let core: LibraryWriting
    @ObservationIgnored private let tell: (String, String) -> Void
    @ObservationIgnored private let closed: () -> Void

    init(core: LibraryWriting, tell: @escaping (String, String) -> Void, closed: @escaping () -> Void) {
        self.core = core
        self.tell = tell
        self.closed = closed
        kind = core.kind()
        isNew = !core.isSaved()
        needsAbout = core.needsAbout()
        savedFile = core.savedFile()
        offered = core.offered()
        follows = !core.isSaved()
        let form = core.form()
        name = form.name
        slug = form.slug
        about = form.about
        agents = form.agents
        body = form.body
        scope = form.scope
        folder = form.folder
        format = form.format
        globs = form.globs
        trigger = form.trigger
        matcher = form.matcher
        command = form.command
        timeout = form.timeout
        events = form.events
        let look = core.look(form: form)
        self.look = look
        triggers = Choices("Trigger", Self.options(look), picked: form.trigger, hasHint: true)
        triggers.changed = { [weak self] in self?.trigger = $0 }
    }

    /// The body, for a field that can be closed.
    var openBody: String? {
        get { body }
        set { body = newValue ?? "" }
    }

    /// What a description keeps of what is typed, and the field for seconds. The
    /// fields go back to that themselves: SwiftUI leaves what is typed in one
    /// whose value is the same again before it looks.
    func kept(about: String) -> String { needsAbout ? libraryAbout(typed: about) : about }
    func kept(timeout: String) -> String { librarySeconds(typed: timeout) }

    private var filled: LibraryForm {
        LibraryForm(
            name: name, slug: slug, about: kept(about: about), agents: agents, body: body, scope: scope, folder: folder,
            format: format, globs: globs, trigger: trigger, matcher: matcher, command: command,
            timeout: kept(timeout: timeout),
            events: events
        )
    }

    private func filledIn() {
        let next = core.look(form: filled)
        guard next != look else { return }
        let hasOthers = next.triggers != look.triggers
        look = next
        guard hasOthers else { return }
        triggers.offer(Self.options(next))
        // It stays while an agent is picked that doesn't have it.
        triggers.show(trigger)
    }

    /// What says to pick one, and those.
    private static func options(_ look: LibraryFormLook) -> [Choices.Option] {
        [Choices.Option(id: "", name: "Select a trigger…")] + look.triggers.map { .init(id: $0.id, name: $0.name) }
    }

    // MARK: What is picked

    /// A hook is for one agent only.
    var isForOne: Bool { kind == .hook }

    /// Picks an agent, or no longer.
    func turn(agent: String) {
        if isForOne {
            agents = [agent]
        } else if agents.contains(agent) {
            agents.removeAll { $0 == agent }
        } else {
            agents.append(agent)
        }
    }

    func turn(event: String) {
        if events.contains(event) { events.removeAll { $0 == event } } else { events.append(event) }
    }

    func pickFolder() {
        pick(files: false) { [weak self] path in self?.folder = path }
    }

    /// Takes what a file says, and its name where there is none yet.
    func importFile() {
        pick(files: true) { [weak self] path in
            guard let self else { return }
            switch await core.read(path: path) {
            case .text(let text, let name):
                body = text
                written += 1
                if self.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { self.name = name }
            case .failed(let why): tell("Couldn't read the file", why)
            }
        }
    }

    /// Has the user pick the file that a hook runs.
    func pickHandler() {
        pick(files: true) { [weak self] path in
            guard let self else { return }
            switch await core.takeHandler(path: path) {
            case .kept(let usual):
                let isEmpty = command.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                if look.mode == .command, isEmpty { command = usual } else { filledIn() }
            case .failed(let why): tell("Couldn't read the file", why)
            }
        }
    }

    func dropHandler() {
        core.dropHandler()
        filledIn()
    }

    /// Asks for one file or folder in the system's window.
    private func pick(files: Bool, _ picked: @escaping @MainActor (String) async -> Void) {
        guard !isPicking else { return }
        isPicking = true
        let panel = NSOpenPanel()
        panel.canChooseFiles = files
        panel.canChooseDirectories = !files
        panel.begin { [weak self] answer in
            self?.isPicking = false
            guard answer == .OK, let url = panel.urls.first else { return }
            let path = files ? url.path(percentEncoded: false) : url.folderPath
            Task { await picked(path) }
        }
    }

    // MARK: Its end

    func save() {
        guard !isSaving, look.isReady else { return }
        error = nil
        isSaving = true
        Task {
            error = await core.save(form: filled)
            isSaving = false
            if error == nil { closed() }
        }
    }

    /// Not while it is being saved: how that goes is to be seen.
    func close() {
        if !isSaving { closed() }
    }

    /// A press beside it must not throw away what was written.
    func pressedBeside() {
        if !look.isChanged { close() }
    }
}

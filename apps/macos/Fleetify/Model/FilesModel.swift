import AppKit
import FleetifyCore
import Observation

/// The files of a session's folder (`workspace/panes/files-view.tsx`).
@MainActor
@Observable
final class FilesModel {
    let session: String
    /// None beside a session that isn't started yet.
    private(set) var look: FilesLook?
    private(set) var settings: FilesSettings
    /// What is typed over the tree.
    var query = "" { didSet { if query != oldValue { search() } } }
    /// The text of the file that shows, and its colours once they are known.
    private(set) var text = ""
    private(set) var colors: [[CodeRun]] = []
    /// Another number means another text than what the user wrote.
    private(set) var stamp = 0
    /// Another number means other colours.
    private(set) var colorStamp = 0
    /// What finds in the text that shows.
    /// The keyboard is on the rows of the tree.
    @ObservationIgnored var isOnRows = false
    @ObservationIgnored weak var writer: FileTextView?
    /// The Markdown file whose text shows, and not its page.
    private(set) var asText: String?
    /// Another number has the keyboard go to the field over the tree.
    private(set) var filterCalls = 0
    /// The row that the keys are at.
    var at: Int?
    /// The file to bring in sight in the tree once its row is there.
    private(set) var wanted: String?

    /// How high the rows of the tree are, and one that says that a folder is
    /// empty.
    static let row: CGFloat = 28
    static let nothing: CGFloat = 26

    /// Where the rows are in the window.
    @ObservationIgnored var treeFrame = CGRect.zero
    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let page = PageScroll(startsAtEnd: false)
    @ObservationIgnored let tree = PageScroll(startsAtEnd: false)
    @ObservationIgnored private let core: Core
    @ObservationIgnored private let book: FileBook?
    @ObservationIgnored private var shown: Shown?
    @ObservationIgnored private var painted: (shown: Shown, isDark: Bool)?
    /// How often the user wrote in it.
    @ObservationIgnored private var typed = 0
    @ObservationIgnored private var isDark = true

    private struct Shown: Equatable {
        let path: String
        let version: Int
    }

    init(core: Core, session: String) {
        self.core = core
        self.session = session
        book = core.fileBook(sessionId: session)
        settings = core.filesSettings()
        texts.scroll = { [weak self] in self?.page.move(by: $0) }
        catchUp()
    }

    /// Goes on until the task that calls this is cancelled, as when the view
    /// closes. The files are followed only meanwhile.
    func follow() async {
        guard let book else { return }
        await withTaskCancellationHandler {
            while await book.next() { catchUp() }
        } onCancel: {
            book.close()
        }
    }

    private func catchUp() {
        guard let next = book?.look(), next != look else { return }
        let before = look?.file
        look = next
        // It may be emptied, as when the session's folder is another.
        if query != next.query { query = next.query }
        let isOther = before?.path != next.file?.path
        if isOther {
            texts.clear()
            page.move(to: 0)
            wanted = next.file?.path
        }
        if let file = next.file, file.line != nil, isOther || file.asked != before?.asked { asText = file.path }
        let now = next.file.flatMap { $0.hasText ? Shown(path: $0.path, version: $0.version) : nil }
        guard now != shown else { return }
        if now?.path != shown?.path { colors = [] }
        shown = now
        text = now == nil ? "" : book?.text() ?? ""
        painted = nil
        typed += 1
        stamp += 1
    }

    /// Looks for the colours of the text, if they aren't known.
    func paint(isDark: Bool, waits: Bool = false) {
        guard let shown, painted?.shown != shown || painted?.isDark != isDark else { return }
        (painted, self.isDark) = ((shown, isDark), isDark)
        let (text, typed) = (text, typed)
        Task {
            // The user can go on writing.
            if waits { try? await Task.sleep(for: .milliseconds(120)) }
            guard typed == self.typed else { return }
            let found = await Task.detached(priority: .userInitiated) {
                colorFile(text: text, path: shown.path, isDark: isDark)
            }.value
            guard let painted, painted.shown == shown, painted.isDark == isDark, typed == self.typed else { return }
            colors = found
            colorStamp += 1
        }
    }

    // MARK: Writing

    /// The user wrote in the file, which has this text now.
    func typed(_ text: String) {
        guard let shown else { return }
        self.text = text
        typed += 1
        book?.edit(path: shown.path, text: text, savesItself: settings.savesItself)
        painted = nil
        paint(isDark: isDark, waits: true)
    }

    func save() { book?.save() }

    /// Drops what the user wrote in the file, and reads it again.
    func discard() { book?.discard() }

    func turnSaving() {
        set(settings.with(savesItself: !settings.savesItself))
        book?.setSavesItself(savesItself: settings.savesItself)
    }

    /// Whether there is a text to find something in.
    var canFind: Bool { file?.hasText == true && !showsPage }

    func find() { if canFind { writer?.find() } }

    // MARK: The file

    var file: FileLooks? { look?.file }

    /// Whether the page of the file shows, and not its text.
    var showsPage: Bool { file.map { $0.isMarkdown && asText != $0.path } ?? false }

    func turnPage() { asText = showsPage ? file?.path : nil }

    func open(_ path: String, line: UInt32? = nil) { book?.open(path: path, line: line) }

    func closeFile() { book?.closeFile() }

    // MARK: The tree

    func turn(_ folder: String) { book?.turn(folder: folder) }

    func unfold(_ folder: String) {
        book?.unfold(folder: folder)
        if !settings.hasTree { set(settings.with(hasTree: true)) }
    }

    func foldAll() { book?.foldAll() }

    func found(_ path: String) { if wanted == path { wanted = nil } }

    private func search() {
        at = nil
        tree.move(to: 0)
        book?.search(query: query)
    }

    func goToFilter() {
        if !settings.hasTree { set(settings.with(hasTree: true)) }
        filterCalls += 1
    }

    func set(_ next: FilesSettings) {
        settings = next
        core.setFilesSettings(settings: settings)
    }

    /// Only for as long as it is pulled: it is kept once it is let go.
    func pull(to width: UInt16) { settings = settings.with(width: width) }

    /// What is at a point of the window: a row of the tree, or the folder itself
    /// beside them. Nothing where the tree isn't.
    func isOnTree(_ point: CGPoint) -> (isThere: Bool, row: TreeRow?) {
        guard settings.hasTree, look?.root != nil, look?.found == .tree, treeFrame.contains(point) else {
            return (false, nil)
        }
        var rest = point.y - treeFrame.minY + tree.place.offset
        for row in look?.rows ?? [] {
            rest -= row.kind == .nothing ? Self.nothing : Self.row
            if rest < 0 { return (true, row.kind == .nothing ? nil : row) }
        }
        return (true, nil)
    }

    // MARK: What is done with files

    func create(_ name: String, in folder: String, isFolder: Bool) async -> String? {
        await book?.create(folder: folder, name: name, isFolder: isFolder)
    }

    func rename(_ path: String, to name: String) async -> String? { await book?.rename(path: path, name: name) }

    func delete(_ path: String) async -> String? { await book?.delete(path: path) }
}

extension FilesSettings {
    func with(
        hasTree: Bool? = nil, place: TreePlace? = nil, width: UInt16? = nil, wraps: Bool? = nil,
        savesItself: Bool? = nil, tab: UInt8? = nil
    ) -> Self {
        FilesSettings(
            hasTree: hasTree ?? self.hasTree, place: place ?? self.place, width: width ?? self.width,
            wraps: wraps ?? self.wraps, savesItself: savesItself ?? self.savesItself, tab: tab ?? self.tab
        )
    }
}

extension AppModel {
    /// Shows a file that belongs to the session that is open, beside its chat.
    func openFile(_ path: String, line: UInt32? = nil) {
        // Fleet's map and a routine's run have nothing beside them.
        guard let session = beside?.session else { return notHereYet("Opening files from here") }
        core.openFile(sessionId: session, path: path, line: line)
        workspace.needFiles(of: session)
        workspace.open(.files)
        // It lies over what was opened from it.
        review?.close()
    }

    /// Names lines of the file that shows in the message that is being written.
    func addToChat(_ lines: ClosedRange<Int>, of files: FilesModel) {
        guard let file = files.file else { return }
        let named = lines.count > 1 ? "\(lines.lowerBound)-\(lines.upperBound)" : "\(lines.lowerBound)"
        composer?.putIn("`\(file.relative):\(named)`")
    }

    func askToCreate(in folder: String, isFolder: Bool, _ files: FilesModel) {
        ask(
            Dialog(
                title: isFolder ? "New folder" : "New file", agree: "Create", field: "",
                namesFile: true
            ) { [weak self] name in
                self?.done { await files.create(name, in: folder, isFolder: isFolder) }
            })
    }

    func askToRename(_ row: TreeRow, _ files: FilesModel) {
        ask(
            Dialog(
                title: "Rename \(row.name)", agree: "Rename", field: row.name, selected: fileStem(name: row.name),
                namesFile: true
            ) { [weak self] name in
                if name != row.name { self?.done { await files.rename(row.path, to: name) } }
            })
    }

    func askToDelete(_ row: TreeRow, _ files: FilesModel) {
        let isFolder = row.kind != .file
        ask(
            Dialog(
                title: isFolder ? "Delete the folder \(row.name)?" : "Delete \(row.name)?",
                message: isFolder
                    ? "Everything in it is deleted too. This can't be undone." : "This can't be undone.",
                agree: "Delete", isDestructive: true
            ) { [weak self] _ in
                self?.done { await files.delete(row.path) }
            })
    }

    /// Does it, and says so if that doesn't work.
    private func done(_ act: @escaping @MainActor () async -> String?) {
        Task { if let why = await act() { tell("That didn't work", why) } }
    }
}

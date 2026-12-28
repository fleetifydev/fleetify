import AppKit
import FleetifyCore
import Observation

/// What the agent of a session remembers (`workspace/panes/memories-view.tsx`).
@MainActor
@Observable
final class MemoriesModel {
    /// The key of the note that isn't there yet.
    static let new = ""

    let session: String
    private(set) var look: MemoriesLook?
    /// What they are searched for.
    var query = "" { didSet { if query != oldValue { catchUp() } } }
    private(set) var opened: Set<String> = []
    /// What is being written, by the card's key.
    private(set) var editors: [String: MemoryEditor] = [:]
    /// The card whose bin was pressed once.
    private(set) var asks: String?
    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let scroll = PageScroll(startsAtEnd: false)
    /// None beside a session that isn't started yet.
    @ObservationIgnored private let core: MemoryBook?
    @ObservationIgnored private var asking: Task<Void, Never>?

    init(core: Core, session: String) {
        self.session = session
        self.core = core.memoryBook(sessionId: session)
        texts.scroll = { [weak self] in self?.scroll.move(by: $0) }
        texts.order = { [weak self] in self?.order() ?? [:] }
        catchUp()
    }

    /// The one that the keyboard is in.
    var writing: MemoryEditor? { editors.values.first(where: \.hasKeyboard) }

    private func order() -> [String: Int] {
        let parts = (look?.sections ?? []).flatMap(\.cards).map(\.key)
        return Dictionary(zip(parts, 0...)) { first, _ in first }
    }

    /// Goes on until the task that calls this is cancelled, as when the view
    /// closes.
    func follow() async {
        guard let core else { return }
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            core.close()
        }
    }

    private func catchUp() {
        let next = core?.look(query: query, now: Int64(Date.now.timeIntervalSince1970 * 1000))
        if next != look { look = next }
    }

    func read() { core?.read() }

    func isOpen(_ card: MemoryCard) -> Bool { opened.contains(card.key) || editors[card.key] != nil }

    func turn(_ card: MemoryCard) {
        guard editors[card.key] == nil else { return }
        if opened.remove(card.key) == nil { opened.insert(card.key) }
    }

    // MARK: Writing

    func turnNew() {
        if editors.removeValue(forKey: Self.new) == nil { writeNew() }
    }

    func writeNew() { editors[Self.new] = MemoryEditor(key: Self.new, kind: .note, title: "", text: "") }

    func write(_ card: MemoryCard) {
        guard editors[card.key] == nil else { return }
        if card.kind != .note { opened.insert(card.key) }
        editors[card.key] = MemoryEditor(key: card.key, kind: card.kind, title: card.title, text: card.text)
    }

    func cancel(_ editor: MemoryEditor) {
        if editors[editor.key] === editor { editors[editor.key] = nil }
    }

    func save(_ editor: MemoryEditor) {
        guard let core, editor.canSave else { return }
        editor.isSaving = true
        Task {
            let key = editor.key == Self.new ? nil : editor.key
            let isSaved = await core.save(kind: editor.kind, key: key, title: editor.title, text: editor.text)
            catchUp()
            editor.isSaving = false
            if isSaved { cancel(editor) }
        }
    }

    /// Asks whether it is meant, and deletes it once it is pressed again.
    func delete(_ card: MemoryCard) {
        asking?.cancel()
        if asks == card.key {
            asks = nil
            core?.delete(kind: card.kind, key: card.key)
            return
        }
        asks = card.key
        asking = Task {
            try? await Task.sleep(for: .milliseconds(2500))
            if !Task.isCancelled { asks = nil }
        }
    }
}

/// What is being written in a card.
@MainActor
@Observable
final class MemoryEditor {
    let key: String
    let kind: MemoryKind
    var title: String
    var text: String
    var isSaving = false
    /// How high the user made it.
    var height: CGFloat?
    var hasTitle = false
    var hasText = false
    @ObservationIgnored private let before: String

    init(key: String, kind: MemoryKind, title: String, text: String) {
        (self.key, self.kind, self.title, self.text, before) = (key, kind, title, text, text)
    }

    var hasKeyboard: Bool { hasTitle || hasText }

    /// The field's text. A field that is closed has none.
    var written: String? {
        get { text }
        set { if let newValue { text = newValue } }
    }

    var canSave: Bool {
        if isSaving { return false }
        guard kind == .note else { return text != before }
        return !title.allSatisfy(\.isWhitespace) && !text.allSatisfy(\.isWhitespace)
    }
}

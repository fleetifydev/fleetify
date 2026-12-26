import AppKit
import FleetifyCore
import Observation

/// Fleet's panel, from when it is first opened beside Fleet's page until the
/// user leaves that. What it shows is the core's; this holds what is typed in it
/// and what of it is open.
@MainActor
@Observable
final class FleetPanelModel {
    static let words = fleetPanelWords()

    /// What it shows. While it can't be seen, it stays as it was.
    private(set) var look: FleetPanelLook?
    /// How many pages of sessions were opened, for each comes in anew.
    private(set) var pages = 0
    /// What of the open page's log shows what came out of it.
    private(set) var unfolded: Set<String> = []

    // MARK: What is asked

    var asksFleet = false
    var question = ""

    // MARK: What Fleet knows

    private(set) var isMemoryOpen = false
    /// What is being put right, and what it is to say.
    private(set) var correcting: String?
    var correction = ""
    private(set) var isAdding = false
    var title = ""
    var detail = ""

    /// Where it is in the window, and where its list and the sessions in that are.
    @ObservationIgnored var place = CGRect.zero
    @ObservationIgnored var list = CGRect.zero
    @ObservationIgnored var rows: [String: CGRect] = [:]

    @ObservationIgnored private let core: FleetPanel
    /// Tells the user what didn't work, and why.
    @ObservationIgnored private let tell: (String, String) -> Void
    /// It is open, and the window can be seen.
    @ObservationIgnored private var isOpen = false
    @ObservationIgnored private var isSeen = true

    init(core: Core, map: FleetMap, tell: @escaping (String, String) -> Void) {
        self.core = core.fleetPanel(map: map)
        self.tell = tell
        Task { [weak self, core = self.core] in
            while await core.next() { self?.catchUp() }
        }
    }

    /// The user leaves Fleet's page.
    func end() { core.close() }

    // MARK: Time

    func setOpen(_ isOpen: Bool) {
        self.isOpen = isOpen
        readOrRest()
    }

    /// Whether the window can be seen.
    func setSeen(_ isSeen: Bool) {
        self.isSeen = isSeen
        readOrRest()
    }

    /// It only reads what the sessions did while the user can see it.
    private func readOrRest() {
        core.setShown(isShown: isOpen && isSeen)
        catchUp()
    }

    /// Shows what is new, if the user can see it.
    func catchUp() {
        guard isOpen, isSeen, let next = core.look() else { return }
        look = next
    }

    // MARK: The sessions

    func open(_ id: String) {
        core.open(sessionId: id)
        pages += 1
        unfolded = []
        catchUp()
    }

    func closePage() {
        core.closePage()
        catchUp()
    }

    func stop() {
        core.stop()
        catchUp()
    }

    /// Those whose turns this app can stop, and those that nobody touched for a
    /// day.
    var running: [String] { core.running() }
    var untouched: [String] { core.untouched() }

    func unfold(_ deed: String) {
        if unfolded.remove(deed) == nil { unfolded.insert(deed) }
    }

    /// Whether it is Fleet's own.
    func isFleets(_ id: String) -> Bool { look?.rows.contains { $0.id == id && $0.isFleets } == true }

    /// The session whose row is at a point of the window.
    func session(at point: CGPoint) -> FleetPanelRow? {
        guard isOpen, let look, look.page == nil, list.contains(point) else { return nil }
        return look.rows.first { rows[$0.id]?.contains(point) == true }
    }

    // MARK: Questions

    var isAsking: Bool { look?.questions.isAsking == true }
    var canAsk: Bool { !isAsking && !question.trimmed.isEmpty }

    /// Opens with the question that asks for all of it, to be sent.
    func catchMeUp() {
        asksFleet = true
        question = Self.words.catchUp
    }

    func ask() {
        guard canAsk else { return }
        let asked = question
        Task {
            guard await core.ask(written: asked) else { return }
            // Another one may have been written into it meanwhile.
            if question.trimmed == asked.trimmed { question = "" }
        }
    }

    // MARK: What Fleet keeps

    func turnMemory() {
        isMemoryOpen.toggle()
        guard isMemoryOpen else { return }
        core.openMemory()
        catchUp()
    }

    func correct(_ one: FleetKept) {
        correction = one.content
        correcting = one.id
    }

    func stopCorrecting() { correcting = nil }

    func saveCorrection() {
        guard let id = correcting, !correction.trimmed.isEmpty else { return }
        let written = correction
        correcting = nil
        Task { say(await core.correct(id: id, written: written)) }
    }

    func forget(_ id: String) {
        Task { say(await core.forget(id: id)) }
    }

    func startAdding() { isAdding = true }

    func stopAdding() {
        isAdding = false
        (title, detail) = ("", "")
    }

    func add() {
        Task {
            let went = await core.add(title: title, detail: detail)
            // What couldn't be added stays, to be tried again.
            if went == .made { stopAdding() }
            say(went)
        }
    }

    private func say(_ went: FleetMemoryChange) {
        if case .failed(let title, let why) = went { tell(title, why) }
    }

    // MARK: The keyboard

    /// Whether the user writes in one of its fields. That may be scrolled out of
    /// sight, but stays in the panel's column, where nothing else is typed.
    func holds(_ typedIn: NSTextView?) -> Bool {
        guard isOpen, let typedIn else { return false }
        let middle = typedIn.convert(typedIn.bounds, to: nil).midX
        return place.minX <= middle && middle <= place.maxX
    }
}

extension String {
    fileprivate var trimmed: String { trimmingCharacters(in: .whitespacesAndNewlines) }
}

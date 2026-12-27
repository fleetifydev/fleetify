import AppKit
import FleetifyCore
import Observation

/// One session's chat as a window shows it: a copy of the core's, kept up to
/// date by its changes, and what the user has open in it.
@MainActor
@Observable
final class ChatModel {
    /// What the answer that is being written is called, where a message has its ID.
    nonisolated static let live = "live"
    /// How many messages show at first, and how many more with each press.
    private static let few = 12
    static let more = 80

    let session: String
    /// What the session is going to be, while it isn't started yet.
    @ObservationIgnored let draft: DraftModel?
    /// Where it is to work instead, while the user picks that.
    private(set) var moving: DraftModel?
    @ObservationIgnored let core: Chat
    @ObservationIgnored let scroll = PageScroll()
    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let composer: ComposerModel

    private(set) var messages: [ChatMessage] = []
    private(set) var live: LiveAnswer?
    private(set) var status: ChatStatus
    /// How many of the messages show, from the end.
    private var window = few
    /// What of the text that grows shows so far.
    private(set) var typed = ""
    /// The session's new name while it is typed in the head.
    var newName: String?
    var isRenaming: Bool { newName != nil }
    /// What its field holds. One that is about to go changes nothing any more.
    var typedName: String {
        get { newName ?? "" }
        set { if isRenaming { newName = newValue } }
    }
    /// Where the name and its menu are in the window.
    @ObservationIgnored var head = CGRect.zero

    @ObservationIgnored private var typing = Typing()
    @ObservationIgnored private var opened: [String: OpenState] = [:]
    /// The addresses of the sign-ins whose code was sent.
    private(set) var signedIn: Set<String> = []
    /// Counts what the core told, for what can't see by itself that it changed.
    private(set) var changes = 0
    @ObservationIgnored private var pictures: [String: NSImage?] = [:]
    /// The cards that sign an agent in, by the message of each. What is typed there
    /// stays while it is scrolled out of sight.
    @ObservationIgnored private var signIns: [String: AgentSignInModel] = [:]
    /// The cards on which Fleet asks where a new agent is to work, likewise.
    @ObservationIgnored private var spawns: [String: SpawnModel] = [:]
    /// The pictures of the web that the user had loaded, by their addresses.
    private(set) var fetched: [String: FetchedPicture] = [:]
    @ObservationIgnored private lazy var frames = Frames { [weak self] in self?.type($0) ?? false }

    /// Something that is open or closed, by itself: only what shows it is drawn
    /// again when it turns.
    @MainActor
    @Observable
    final class OpenState {
        fileprivate(set) var isOpen: Bool

        fileprivate init(isOpen: Bool) { self.isOpen = isOpen }
    }

    /// `isInside` when it is on a page in front of Fleet's map.
    convenience init(core: Core, session: String, isInside: Bool = false) {
        self.init(core.chat(sessionId: session), session: session, draft: nil)
        guard isInside else { return }
        composer.stands = { .front }
        // The keyboard stays where it is.
        composer.startsFocused = false
    }

    /// Fleet's own chat, whose composer is under its map.
    convenience init(fleet core: Core, map: FleetMap) {
        self.init(core.fleetChat(map: map), session: "__fleet__", draft: nil, isFleets: true)
    }

    /// The chat of a session that isn't started yet. All of those have one ID.
    convenience init(draft: SessionDraft) {
        self.init(draft.chat(), session: "__composer__", draft: DraftModel(core: draft))
    }

    /// What the agent `id` does that the one of `session` started.
    convenience init(runOf id: String, in session: String, core: Core) {
        self.init(core.agentRun(sessionId: session, agentId: id), session: session, draft: nil)
    }

    private init(_ core: Chat, session: String, draft: DraftModel?, isFleets: Bool = false) {
        self.session = session
        self.draft = draft
        self.core = core
        status = ChatStatus(
            running: false, loaded: false, hasOlder: false, loadingOlder: false, isLanding: draft != nil,
            isUnset: false, canClear: false, progress: [], given: [:], agent: nil, agents: 0, agentWorks: false
        )
        composer = ComposerModel(core: core.composer(), isOnMap: isFleets)
        draft?.composer = composer
        scroll.nearStart = { [weak self] in self?.loadOlder() }
        texts.scroll = { [weak self] in self?.scroll.move(by: $0) }
        texts.order = { [weak self] in self?.order() ?? [:] }
    }

    // MARK: Another place to work

    /// Has the user pick another place for the session: the row over the
    /// composer comes back until something was picked in it.
    func pickPlace(in app: AppModel) {
        guard let model = showRow(in: app) else { return }
        model.act { $0.lookAt(tab: .remote) }
        model.show(.source)
    }

    /// Before anything was said in the chat, the row is there by itself.
    func showPlace(in app: AppModel) {
        if status.isUnset { _ = showRow(in: app) } else { endPicking() }
    }

    private func showRow(in app: AppModel) -> DraftModel? {
        guard draft == nil, let place = app.core.placeOf(sessionId: session) else { return nil }
        takeRowAway()
        let model = DraftModel(core: place)
        model.composer = composer
        model.picked = { [weak self, weak app] what in
            guard let self else { return }
            takeRowAway()
            // A new one, which takes another pick.
            if let app, status.isUnset { showPlace(in: app) }
            switch what {
            case .place where status.isUnset: Task { [weak self] in await self?.move(to: place, in: app) }
            case .place(let question): app?.askToMove(place, question)
            case .tools(let server, let folder): composer.act { $0.attachServerIn(id: server, folder: folder) }
            }
        }
        moving = model
        Task { await model.follow() }
        return model
    }

    /// Nothing was said yet, so there is nothing to ask about.
    private func move(to place: SessionDraft, in app: AppModel?) async {
        guard let why = await place.moveSession() else { return }
        app?.tell("Couldn't move the session", why)
    }

    /// The row goes again, unless nothing was said yet.
    func endPicking() {
        if !status.isUnset { takeRowAway() }
    }

    private func takeRowAway() {
        guard let model = moving else { return }
        moving = nil
        model.leave()
        // Another menu of the row opened in its place.
        if [.source, .branches, .history].contains(composer.open) { composer.close() }
    }

    // MARK: What shows

    /// How many earlier messages don't show.
    var hidden: Int { max(0, messages.count - window) }

    var shown: ArraySlice<ChatMessage> { messages[hidden...] }

    /// The answer that is being written. While the conversation is compacted,
    /// it doesn't show.
    var shownLive: LiveAnswer? {
        let isCompacting = status.progress.contains { $0.since != nil }
        return status.running && !isCompacting ? live : nil
    }

    private func order() -> [String: Int] {
        var order: [String: Int] = [:]
        func add(_ part: String) { order[part] = order.count }
        for message in messages {
            add(message.id)
            guard case .turn(let turn) = message.body else { continue }
            // What was folded away is under the answer.
            for nth in turn.work.indices { add(turn.part(nth)) }
            for message in turn.after { add(message.id) }
        }
        add(Self.live)
        return order
    }

    func showEarlier() {
        scroll.growsAbove()
        window += Self.more
    }

    /// What the user said, to go back to.
    private(set) var asks: [Ask] = []
    /// Where on the page the user's messages start that show.
    @ObservationIgnored var places: [String: CGFloat] = [:]
    @ObservationIgnored private var jump: Task<Void, Never>?

    /// One of the user's messages, for the outline.
    struct Ask: Equatable, Identifiable {
        let id: String
        let text: String
    }

    /// The place of the last of them that is above this height of the page. One
    /// that doesn't show is above all that does.
    func passed(at height: CGFloat) -> Int {
        asks.lastIndex { places[$0.id].map { $0 <= height } ?? true } ?? 0
    }

    /// Goes to the user's message `id`, or to the start of all.
    func go(to id: String?) {
        let at = id.map { id in messages.firstIndex { $0.id == id } } ?? 0
        guard let at else { return }
        if at < hidden {
            scroll.growsAbove()
            window = messages.count - at
        }
        jump?.cancel()
        jump = Task { [weak self] in
            // What is new is laid out first.
            for _ in 0..<60 {
                try? await Task.sleep(for: .milliseconds(34))
                guard !Task.isCancelled, let self else { return }
                guard let id else { return scroll.leave(to: 0) }
                if let place = places[id] { return scroll.leave(to: place - Self.underHeader) }
            }
        }
    }

    /// How far under the page's top such a message comes: the header lies over it.
    private static let underHeader: CGFloat = 44

    private func loadOlder() {
        if status.loaded, status.hasOlder, !status.loadingOlder { core.loadOlder() }
    }

    // MARK: What is open

    /// Whether something is open, which is at first as `isOpen` says.
    func state(of key: String, isOpen: Bool = false) -> OpenState {
        if let known = opened[key] { return known }
        let state = OpenState(isOpen: isOpen)
        opened[key] = state
        return state
    }

    func turn(_ state: OpenState) { state.isOpen.toggle() }

    /// Opens a row, or closes it, and brings into view what it opens onto.
    func turn(_ state: OpenState, revealing key: String) {
        state.isOpen.toggle()
        scroll.reveal(key)
    }

    func send(code: String, for url: String) {
        guard signedIn.insert(url).inserted else { return }
        core.sendAuthCode(code: code)
    }

    /// The picture that `key` names, in the `data:` address that `address` says.
    /// That is asked once: such an address is as long as its picture.
    func picture(_ key: String, _ address: () -> String?) -> NSImage? {
        if let known = pictures[key] { return known }
        let picture = address().flatMap { readPicture(in: $0) }
        pictures[key] = .some(picture)
        return picture
    }

    /// What the card that signs an agent in works with.
    func signIn(_ card: SignInCard, core: Core) -> AgentSignInModel {
        if let known = signIns[card.message] { return known }
        let model = AgentSignInModel(core: core, card: card)
        signIns[card.message] = model
        return model
    }

    /// The card in this message on which Fleet asks where a new agent is to work.
    func spawn(_ message: String) -> SpawnModel? {
        if let known = spawns[message] { return known }
        let model = core.spawnCard(messageId: message).map(SpawnModel.init)
        spawns[message] = model
        return model
    }

    /// Loads the picture at `address` on the web, once.
    func fetch(_ address: String, from core: Core) {
        guard fetched[address] == nil else { return }
        fetched[address] = .underway
        Task { [weak self] in
            let picture = await core.fetchPicture(address)
            self?.fetched[address] = picture
        }
    }

    // MARK: What the core tells

    /// Follows the chat until the task that calls this is cancelled.
    func follow() async {
        let updates = core.subscribe()
        await withTaskCancellationHandler {
            while let update = await updates.next() { apply(update) }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    private func apply(_ update: ChatUpdate) {
        let (hadMessages, wasRunning) = (messages, status.running)
        let first = shown.first?.id
        let hadMore = hidden > 0
        var next = messages
        var (isNew, isFirst) = (false, false)
        switch update {
        case .reset(let chat):
            (isNew, isFirst) = (true, !status.loaded)
            next = chat.messages
            show(chat.live)
            show(chat.status)
        case .changes(let changes):
            for change in changes {
                switch change {
                case .spliced(let at, let removed, let new):
                    isNew = true
                    next.replaceSubrange(at..<at + removed, with: new)
                case .updated(let at, let message):
                    isNew = true
                    next[at] = message
                case .live(let live): show(live)
                case .status(let status): show(status)
                }
            }
        }
        if isNew {
            if scroll.isAway {
                // What the user reads doesn't make room for what is new.
                if let at = next.firstIndex(where: { $0.id == first }) { window = max(window, next.count - at) }
                let start = max(0, next.count - window)
                let isOtherStart = start < next.count && next[start].id != first
                if isOtherStart || start > 0 && !hadMore { scroll.growsAbove() }
            }
            if hadMessages != next {
                messages = next
                let now = next.compactMap { message in message.ask.map { Ask(id: message.id, text: $0) } }
                if now != asks { asks = now }
            }
        }
        changes += 1
        scroll.isGrowing = status.running
        // An answer that grows is followed smoothly, but a new message is not:
        // what it puts in place of something else would all go by.
        if !scroll.isAway, isNew || wasRunning && !status.running { scroll.goToEnd(for: isFirst ? 0.5 : 0.15) }
    }

    private func show(_ next: ChatStatus) {
        if next != status { status = next }
    }

    private func show(_ next: LiveAnswer?) {
        if next != live { live = next }
        var text = ""
        if let next, let growing = next.growing, case .text(let all) = next.pieces[growing] { text = all }
        typing.set(text)
        if typing.text != typed { typed = typing.text }
        if !typing.isDone { frames.start() }
    }

    private func type(_ passed: Double) -> Bool {
        typing.goOn(passed)
        typed = typing.text
        return !typing.isDone
    }
}

/// The last text of an answer shows letter by letter.
private struct Typing {
    private var all = ""
    /// How many bytes of it show.
    private var shown = 0

    var isDone: Bool { shown >= all.utf8.count }

    var text: String {
        isDone ? all : String(all.unicodeScalars[..<all.utf8.index(all.startIndex, offsetBy: shown)])
    }

    mutating func set(_ text: String) {
        guard text != all else { return }
        // The same text goes on, or another one starts, which then shows at once.
        let start = String(self.text.unicodeScalars.prefix(16))
        let goesOn = shown == 0 || text.utf8.count >= shown && text.hasPrefix(start) && isWhole(text, at: shown)
        all = text
        if !goesOn { shown = text.utf8.count }
    }

    /// Whether a letter ends after so many bytes.
    private func isWhole(_ text: String, at bytes: Int) -> Bool {
        let at = text.utf8.index(text.startIndex, offsetBy: bytes)
        return String.Index(at, within: text.unicodeScalars) != nil
    }

    /// Shows what is typed in `passed` seconds.
    mutating func goOn(_ passed: Double) {
        let letters = all.unicodeScalars
        let at = all.utf8.index(all.startIndex, offsetBy: shown)
        let rest = letters.distance(from: at, to: letters.endIndex)
        let isStill = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        let aFrame = Double(min(max((rest + 9) / 10, 6), 64))
        let count = isStill ? rest : max(1, Int((aFrame * passed * 60).rounded()))
        let next = letters.index(at, offsetBy: count, limitedBy: letters.endIndex) ?? letters.endIndex
        shown = all.utf8.distance(from: all.startIndex, to: next)
    }
}

/// What a `data:` address holds, or nothing where `address` is another text.
func dataIn(_ address: String) -> Data? {
    guard address.prefix(5).lowercased() == "data:", let comma = address.firstIndex(of: ",") else { return nil }
    let said = String(address[address.index(after: comma)...])
    if address[..<comma].lowercased().hasSuffix(";base64") {
        return Data(base64Encoded: said, options: .ignoreUnknownCharacters)
    }
    return said.removingPercentEncoding.map { Data($0.utf8) }
}

/// The picture that these bytes are. None if it has more than so many pixels.
func readPicture(_ data: Data, most: Int = .max) -> NSImage? {
    guard let image = NSBitmapImageRep(data: data) else { return nil }
    guard image.pixelsWide * image.pixelsHigh <= most else { return nil }
    // As a browser shows it: a point for each pixel, whatever it says of itself.
    let size = NSSize(width: image.pixelsWide, height: image.pixelsHigh)
    guard size.width > 0, size.height > 0 else { return nil }
    let picture = NSImage(size: size)
    image.size = size
    picture.addRepresentation(image)
    return picture
}

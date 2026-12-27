import AppKit
import FleetifyCore
import Observation

/// What the user opened in an open card of Fleet's map. It is forgotten when the
/// card closes.
@MainActor
@Observable
final class FleetCardLook {
    /// The turns that were opened or closed by hand.
    var turns: [String: Bool] = [:]
    var steps: Set<String> = []
    var replies: Set<String> = []
    /// The file whose changes show.
    var file: String?
    /// The button whose message was just sent.
    private(set) var sent: String?
    @ObservationIgnored private var saying: Task<Void, Never>?

    /// Says on a button for a moment that its message went out.
    func note(sent name: String) {
        sent = name
        saying?.cancel()
        saying = Task { [weak self] in
            guard await rest(fleetPace().sentFor) else { return }
            self?.sent = nil
        }
    }
}

/// The user's own answer to a question on an open card, for the field that it is
/// written in.
@MainActor
@Observable
final class FleetOwnWords {
    struct Place: Hashable {
        let session: String
        /// What the session asks may be another one's by the time that the
        /// field is gone.
        let request: String
        let question: Int
    }

    let map: FleetMapModel
    let place: Place

    init(map: FleetMapModel, place: Place) {
        self.map = map
        self.place = place
    }

    var text: String {
        get {
            if let words = map.written[place] { return words }
            guard case .questions(let form) = map.works[place.session]?.asks, form.requestId == place.request,
                form.questions.indices.contains(place.question)
            else { return "" }
            return form.questions[place.question].own
        }
        set {
            if newValue != text { map.write(newValue, at: place) }
        }
    }
}

/// What is done in and with the open cards.
extension FleetMapModel {
    /// Whether an open card's body is at a point of the map's view. It lies over
    /// the view that hears the pointer.
    func isOnBody(_ point: CGPoint) -> Bool {
        guard front.inside == nil, !isUnderCover(point) else { return false }
        return cards.contains { card in
            guard let open = card.open else { return false }
            let place = card.spot.place(under: camera)
            return CGRect(x: place.minX, y: place.minY + open.face, width: place.width, height: open.body)
                .contains(point)
        }
    }

    /// The body of a card is this high, px of the map, when all of it shows.
    func measured(_ id: String, _ height: CGFloat) {
        heights[id] = height
        act { $0.measured(sessionId: id, body: height) }
    }

    func toggle(_ id: String) {
        act { $0.toggle(sessionId: id) }
    }

    /// Something in a card was scrolled, which the camera waits for.
    func cardScrolled() {
        act { $0.cardScrolled() }
    }

    /// A field in a card has the keyboard, or no longer has it. Another one may
    /// have got it before this one says that it lost it.
    func setTyping(_ isTyping: Bool, at place: FleetOwnWords.Place) {
        guard isTyping || typedAt == place else { return }
        typedAt = isTyping ? place : nil
        act { $0.setTyping(isTyping: isTyping) }
    }

    /// The pointer was pressed anew, wherever that is on the map.
    func forgetClick() {
        act { $0.forgetClick() }
    }

    func showEarlier(_ id: String, _ shows: Bool) {
        act { $0.showEarlier(sessionId: id, shows: shows) }
    }

    // MARK: Answers

    func permit(_ id: String, _ request: String, allow: Bool, always: Bool) {
        act { $0.permit(sessionId: id, requestId: request, allow: allow, always: always) }
    }

    func pick(_ id: String, _ request: String, _ question: Int, _ option: String) {
        act { $0.pick(sessionId: id, requestId: request, question: UInt32(question), option: option) }
    }

    func write(_ words: String, at place: FleetOwnWords.Place) {
        written[place] = words
        act {
            $0.write(
                sessionId: place.session, requestId: place.request, question: UInt32(place.question), words: words
            )
        }
    }

    func submit(_ id: String, _ request: String) {
        act { $0.submit(sessionId: id, requestId: request) }
    }

    func skip(_ id: String, _ request: String) {
        act { $0.skip(sessionId: id, requestId: request) }
    }

    // MARK: Its session

    func send(_ reply: FleetQuickReply, to id: String) {
        act { $0.send(sessionId: id, text: reply.text) }
        look(of: id).note(sent: reply.name)
    }

    func stop(_ id: String) {
        act { $0.stop(sessionId: id) }
    }

    /// The session whose card is at a point of the window, which is selected.
    func card(at point: CGPoint) -> String? {
        let onMap = CGPoint(x: point.x - place.minX, y: point.y - place.minY)
        guard place.contains(point), !isUnderCover(onMap) else { return nil }
        return act { $0.cardAt(x: onMap.x, y: onMap.y) }
    }

    /// Does something with a session. The map says how it went, and this why it
    /// didn't work.
    func carryOut(_ deed: FleetDeed, on id: String) async -> String? {
        let why = await core.carryOut(sessionId: id, deed: deed)
        act { _ in }
        return why
    }

    func say(what: String) {
        act { $0.say(what: what) }
    }
}

extension AppModel {
    /// Has a map be the one that shows.
    func show(_ map: FleetMapModel) {
        map.isCovered = { [weak self] in self?.isCovered == true }
        map.focusChanged = { [weak self] hasKeyboard in
            if !hasKeyboard, let self, case .card = menu { closeMenu() }
        }
        map.run = { [weak self, weak map] errand in
            if let self, let map { run(errand, from: map) }
        }
        map.prepares = { [weak self] chat in
            self?.prepare(chat.composer) { [weak chat] in chat?.scroll.goToEnd() }
        }
        map.talk.prepares { [weak map] in map?.prepares($0) }
        map.talk.stands = { [weak map] in
            guard let map else { return .page }
            return map.talks ? .page : map.front.isDived ? .front : .map
        }
        fleetMap = map
    }

    /// Goes on from a key that the map got, or from a button under it. False
    /// when that meant nothing.
    @discardableResult
    func goOn(from key: FleetKey, on map: FleetMapModel) -> Bool {
        switch key {
        case .unused: return false
        case .used: break
        case .finds: map.dock.search()
        case .opens(let id): open(id)
        case .writes: map.composer?.focus()
        case .works: workspace.change { $0.toggle() }
        case .starts: newSession()
        }
        return true
    }

    /// Does what the control centre leaves to the app.
    private func run(_ errand: FleetDeskErrand, from map: FleetMapModel) {
        switch errand {
        case .openProviders: openSettings(.providers)
        case .openSession(let id): open(id)
        case .write(let id):
            map.act { $0.replyTo(sessionId: id) }
            map.talk.composer.focus()
        case .writeAll:
            map.act { $0.writeToAll() }
            map.talk.composer.focus()
        case .new(let folder):
            newSession()
            if let folder { chat?.draft?.work(in: folder) }
        case .archive(let ids):
            for id in ids { archive(id) }
        case .carryOut(let id, let deed): act(deed, onCard: id)
        case .tellMode(let mode): map.talk.composer.act { $0.setFleetMode(mode: mode) }
        case .copyBranch(let name):
            copyToPasteboard(name)
            map.say(what: "Branch copied")
        }
    }

    /// Does something with a session from the menu of its card.
    func act(_ deed: FleetDeed, onCard id: String) {
        closeMenu()
        Task { await carry(deed, on: id) }
    }

    /// The same, for whoever waits until it is done.
    func carry(_ deed: FleetDeed, on id: String) async {
        guard let why = await fleetMap?.carryOut(deed, on: id) else { return }
        tell("\(deed.name) did not work", why)
    }

    /// Archives the agent that the user is inside of, which leads back out.
    func archiveInside(_ cockpit: FleetCockpit) {
        fleetMap?.say(what: "Archived 1 agent")
        archive(cockpit.id)
    }

    /// Has the name of the agent typed in the header, that the user is inside of.
    func startRenaming(_ cockpit: FleetCockpit) {
        cockpit.newName = sessions.facts(sessionId: cockpit.id)?.title ?? ""
    }

    /// Gives it the name that was typed, if one was.
    func keepName(of cockpit: FleetCockpit) {
        guard let typed = cockpit.newName else { return }
        cockpit.newName = nil
        let (new, id) = (typed.trimmingCharacters(in: .whitespacesAndNewlines), cockpit.id)
        guard !new.isEmpty, let facts = sessions.facts(sessionId: id), facts.title != new else { return }
        Task {
            guard let why = await fleetMap?.rename(id, new) else { return }
            tell("Rename did not work", why)
        }
    }
}

extension FleetDeed {
    /// What its row of the menu says.
    var name: String {
        switch self {
        case .stop: "Stop"
        case .restart: "Restart"
        case .fork: "Fork"
        case .pin: "Pin"
        case .unpin: "Unpin"
        case .reset: "Reset"
        }
    }
}

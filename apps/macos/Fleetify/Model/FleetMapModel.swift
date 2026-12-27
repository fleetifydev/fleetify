import AppKit
import FleetifyCore
import Observation
import SwiftUI

/// Fleet's map, for as long as it shows. The core moves it: this gives it time,
/// tells it what the pointer and the keys do, and holds what it looks like.
@MainActor
@Observable
final class FleetMapModel {
    /// How many frames the map needs.
    enum Frames {
        /// It rests.
        case none
        /// Its lines breathe while an agent works.
        case few
        case all
    }

    @ObservationIgnored let core: FleetMap

    // What it looks like. Each part changes on its own: a frame draws only what
    // is new in it.
    private(set) var camera = FleetCamera(x: 0, y: 0, zoom: 1)
    /// How large the cards' text is on the map.
    private(set) var text: CGFloat = 0
    private(set) var heads: [FleetHead] = []
    private(set) var folds: [FleetFold] = []
    private(set) var cards: [FleetCardSpot] = []
    private(set) var faces: [String: FleetCard] = [:]
    /// What is under the faces of those that are open.
    private(set) var works: [String: FleetWork] = [:]
    /// What the user wrote in their fields since the core drew them last. One
    /// that lags behind would lose letters.
    var written: [FleetOwnWords.Place: String] = [:]
    /// The one of those fields that has the keyboard.
    @ObservationIgnored var typedAt: FleetOwnWords.Place?
    private(set) var cursor = FleetCursor(at: nil, isOn: false, hasArrived: false)
    private(set) var chips: [FleetChip] = []
    private(set) var up: FleetWayUp?
    private(set) var station: FleetSide?
    private(set) var meanwhile: FleetMeanwhile?
    private(set) var wiring = FleetWiring(strokes: [], stations: [], hub: nil, isMoving: false, breathes: false)
    /// What stands over it: the island, and while they are open the activity feed
    /// and the sheet of keys.
    private(set) var island: FleetIsland?
    private(set) var feed: [FleetFeedLine]?
    private(set) var keys: [FleetKeyRow]?
    /// The island may be open.
    @ObservationIgnored let dock: FleetDock
    /// What stands under it.
    @ObservationIgnored let talk: FleetTalk
    /// Fleet's panel beside its page, from when it was first opened.
    var panel: FleetPanelModel?
    /// What stands in front of it, and how far that is on its way in or out.
    private(set) var front = FleetFront(inside: nil, isDived: false, hasLanded: false, isMapSeen: true, agent: nil)
    private(set) var dive = onlyMap
    private(set) var cockpit: FleetCockpit?
    /// Fleet's own chat is in its place.
    private(set) var talks = false
    /// Where those are in the window.
    @ObservationIgnored var covers: [FleetCover: CGRect] = [:]

    /// For the view that the pointer is on.
    @ObservationIgnored private(set) var hand = FleetHand.open
    @ObservationIgnored private(set) var tips = FleetTips()
    /// Asks that view for frames, whenever another number of them is needed.
    @ObservationIgnored var pace: (Frames) -> Void = { _ in }
    @ObservationIgnored private(set) var frames = Frames.none
    /// That view, which hears the pointer.
    @ObservationIgnored weak var surface: FleetSurfaceView?
    /// Whether a menu or a dialog is open over the map.
    @ObservationIgnored var isCovered: () -> Bool = { false }
    /// The window became the one that has the keyboard, or no longer is.
    @ObservationIgnored var focusChanged: (Bool) -> Void = { _ in }
    /// Does what the control centre leaves to the app.
    @ObservationIgnored var run: (FleetDeskErrand) -> Void = { _ in }
    /// Has the app do for a chat what that can't do itself.
    @ObservationIgnored var prepares: (ChatModel) -> Void = { _ in }
    /// Where that view is in the window.
    @ObservationIgnored private(set) var place = CGRect.zero
    @ObservationIgnored private var looks: [String: FleetCardLook] = [:]
    /// How high the bodies of the open cards are, px of the map.
    @ObservationIgnored var heights: [String: CGFloat] = [:]

    /// Something moves, so the core has to be given each frame.
    @ObservationIgnored private var isMoving = false
    /// It looks different from what was drawn last.
    @ObservationIgnored private var isStale = true
    /// Something covers the whole map.
    @ObservationIgnored private(set) var isUnderneath = false
    @ObservationIgnored private var welcoming: Task<Void, Never>?
    @ObservationIgnored private var goingOn: Task<Void, Never>?
    @ObservationIgnored private let app: Core

    /// Nothing is in front of it.
    private static let onlyMap = FleetLook(
        scale: 1, at: FleetPoint(x: 0, y: 0), map: 1, page: 0, size: 1, content: 1, composer: 1
    )

    init(core: Core, isReduced: Bool) {
        app = core
        self.core = core.fleetMap(ruler: SystemRuler(), isReduced: isReduced)
        dock = FleetDock(core: core)
        talk = FleetTalk(core: core, map: self.core)
        dock.map = self
        talk.map = self
    }

    // MARK: Time

    /// Follows what the map is drawn from until the task that calls this is
    /// cancelled. After that the map is over.
    func follow() async {
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.followCore() }
            group.addTask { await self.lookAround() }
            group.addTask { await self.talk.follow() }
        }
        welcoming?.cancel()
        goingOn?.cancel()
        cockpit?.leave()
        dock.close()
        panel?.end()
    }

    private func followCore() async {
        await withTaskCancellationHandler {
            repeat {
                core.look()
                isStale = true
                stir()
            } while await core.next()
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            core.close()
        }
    }

    private func lookAround() async {
        let every = fleetPace().lookAround
        while await rest(every) { act { $0.lookAround() } }
    }

    /// Does something to the map, and sees to what that leaves to do.
    @discardableResult
    func act<Result>(_ what: (FleetMap) -> Result) -> Result {
        let result = what(core)
        stir()
        return result
    }

    private func stir() {
        let stirred = core.stirred()
        if stirred.moves { isMoving = true }
        if stirred.redraws { isStale = true }
        if let top = stirred.top {
            change(\.island, to: top.island)
            change(\.feed, to: top.feed)
            change(\.keys, to: top.keys)
        }
        if let below = stirred.below { talk.show(below) }
        if let front = stirred.front { take(front) }
        change(\.dive, to: front.inside == nil ? Self.onlyMap : core.diveLook())
        if let answered = stirred.answered { goOn(from: answered) }
        if stirred.moves || stirred.redraws || stirred.top != nil { dock.control?.mapChanged() }
        keepPace()
    }

    private func keepPace() {
        // Behind a page only what moves on the map goes on, unseen.
        let needed: Frames =
            if isUnderneath || !front.isMapSeen && !isMoving {
                .none
            } else if isMoving || isStale || wiring.isMoving {
                .all
            } else {
                wiring.breathes ? .few : .none
            }
        guard needed != frames else { return }
        frames = needed
        pace(needed)
    }

    /// Moves on by a frame, and takes how the map looks now.
    func frame() {
        let wasMoving = isMoving
        if isMoving { isMoving = core.frame() }
        stir()
        let isNew = isStale || wasMoving
        isStale = isNew && !front.isMapSeen
        guard front.isMapSeen else { return keepPace() }
        if isNew {
            take(core.drawing())
            // A small difference counts only once the camera rests.
            for (id, height) in heights { core.measured(sessionId: id, body: height) }
            stir()
        }
        if isNew || wiring.isMoving || wiring.breathes { change(\.wiring, to: core.wiring()) }
        keepPace()
    }

    /// Goes on to the next that waits, a moment after a key answered one.
    private func goOn(from id: String) {
        goingOn?.cancel()
        goingOn = Task { [weak self] in
            guard await rest(fleetPace().afterAnswer), let self, !isBusyInside else { return }
            act { $0.goOnFrom(sessionId: id) }
        }
    }

    /// Follows the user into an agent or into Fleet, and out again.
    private func take(_ next: FleetFront) {
        let before = front
        front = next
        let agent = next.inside?.agent
        if cockpit?.id != agent {
            cockpit?.leave()
            cockpit = agent.map { FleetCockpit(id: $0) }
        }
        if before.isDived != next.isDived || next.isDived && before.inside != next.inside {
            if next.isDived { dock.leave() }
            talk.composer.close()
            talk.closePeek()
            // Nothing would show that it still listens.
            if isInAgent { talk.composer.stopListening() }
            // The composer that had the keyboard may go.
            if !talks, !isCovered() { surface?.window?.makeFirstResponder(surface) }
        }
        if next.hasLanded, let cockpit, cockpit.chat == nil {
            let chat = ChatModel(core: app, session: cockpit.id, isInside: true)
            prepares(chat)
            cockpit.land(chat)
        }
        talk.watchFolder()
    }

    /// The map shows again in place of the chat, whose composer had the keyboard.
    func takeKeyboard() {
        guard talk.composer.hasKeyboard, let window = talk.composer.field?.window else { return }
        // A view that is about to come takes it itself.
        window.makeFirstResponder(surface?.window === window ? surface : nil)
    }

    /// Fleet's own chat takes the map's place, or gives it back.
    func setTalking(_ talks: Bool) {
        guard talks != self.talks else { return }
        self.talks = talks
        if talks { dock.leave() }
        act { $0.setTalking(talks: talks) }
    }

    /// What the user opened in an open card.
    func look(of id: String) -> FleetCardLook {
        if let look = looks[id] { return look }
        let look = FleetCardLook()
        looks[id] = look
        return look
    }

    private func take(_ drawing: FleetDrawing) {
        change(\.camera, to: drawing.camera)
        change(\.text, to: drawing.text)
        change(\.heads, to: drawing.heads)
        change(\.folds, to: drawing.folds)
        for face in drawing.faces { faces[face.id] = face }
        for work in drawing.works { works[work.id] = work }
        if !written.isEmpty { written = [:] }
        let isGone = { (id: String) in !drawing.unfolded.contains(id) }
        for id in works.keys.filter(isGone) { works[id] = nil }
        for id in looks.keys.filter(isGone) { looks[id] = nil }
        for id in heights.keys.filter(isGone) { heights[id] = nil }
        change(\.cards, to: drawing.cards)
        change(\.cursor, to: drawing.cursor)
        change(\.chips, to: drawing.chips)
        change(\.up, to: drawing.up)
        change(\.station, to: drawing.station)
        change(\.meanwhile, to: drawing.meanwhile)
        hand = drawing.hand
        tips.hub = drawing.hub
        tips.hint = drawing.hint
    }

    /// Whoever reads a part hears of it only when it is another one.
    private func change<Part: Equatable>(_ part: ReferenceWritableKeyPath<FleetMapModel, Part>, to new: Part) {
        if self[keyPath: part] != new { self[keyPath: part] = new }
    }

    // MARK: Its view

    func setField(_ size: CGSize) {
        act { $0.setField(width: size.width, height: size.height) }
    }

    /// Where the map's view is in the window, which also says how large.
    func setPlace(_ place: CGRect) {
        self.place = place
        setField(place.size)
    }

    func setReduced(_ isReduced: Bool) {
        act { $0.setReduced(isReduced: isReduced) }
    }

    /// Whether the settings are over it. It stays as it is until they are gone.
    func setUnderneath(_ isUnderneath: Bool) {
        self.isUnderneath = isUnderneath
        isStale = true
        keepPace()
    }

    func setFocused(_ isFocused: Bool) {
        act { $0.setFocused(isFocused: isFocused) }
        focusChanged(isFocused)
    }

    /// The window came into sight or went out of it. After a while away, the
    /// user is told what happened meanwhile.
    func setVisible(_ isVisible: Bool) {
        guard act({ $0.setVisible(isVisible: isVisible) }) else { return }
        welcoming?.cancel()
        welcoming = Task { [weak self] in
            let pace = fleetPace()
            guard await rest(pace.welcomeAfter) else { return }
            self?.act { $0.greet() }
            guard await rest(pace.welcomeFor) else { return }
            self?.act { $0.endGreeting() }
        }
    }

    // MARK: The pointer, whose places are from the map's top left corner

    func pressed(at point: CGPoint, isMiddle: Bool) {
        act { $0.pressed(isMiddle: isMiddle, x: point.x, y: point.y) }
    }

    func moved(to point: CGPoint, isHeld: Bool) {
        act { $0.moved(x: point.x, y: point.y, isHeld: isHeld) }
    }

    func left() {
        act { $0.left() }
    }

    func released(at point: CGPoint, isMiddle: Bool, count: Int, picks: Bool) {
        let count = UInt32(clamping: count)
        act { $0.released(isMiddle: isMiddle, x: point.x, y: point.y, count: count, picks: picks) }
    }

    func scrolled(by delta: CGSize, isNotch: Bool) {
        act { $0.scrolled(dx: delta.width, dy: delta.height, isNotch: isNotch) }
    }

    func zoomed(at point: CGPoint, by factor: CGFloat) {
        act { $0.zoomed(x: point.x, y: point.y, factor: factor) }
    }

    /// Does what a click on a node does.
    func press(_ node: FleetNode) {
        act { $0.press(node: node) }
    }

    func next(of sessions: [String]) {
        act { $0.nextOf(sessions: sessions) }
    }

    func goUp() {
        act { $0.goUp() }
    }

    func recenter() {
        act { $0.recenter() }
    }

    // MARK: What stands over it

    /// Lets only the sessions in this state stay, or all of them again.
    func filter(by standing: FleetStanding) {
        act { $0.filterBy(standing: standing) }
    }

    func toggleFeed() {
        act { $0.toggleFeed() }
    }

    func toggleKeys() {
        act { $0.toggleKeys() }
    }

    func goTo(_ session: String) {
        act { $0.goToSession(sessionId: session) }
    }

    /// The first press only has the button ask.
    func pressStopAll() {
        act { $0.pressStopAll() }
    }

    func leftStopAll() {
        act { $0.leftStopAll() }
    }

    /// Whether some of that is at a point of the map's view.
    func isUnderCover(_ point: CGPoint) -> Bool {
        let point = CGPoint(x: point.x + place.minX, y: point.y + place.minY)
        return covers.values.contains { $0.contains(point) } || talk.composer.isOver(point)
    }

    // MARK: Who the composer writes to

    /// Does what a button of the bar says. What is left to do is the app's.
    func carry(_ act: FleetBarAct) -> FleetKey {
        let again = isPressedAgain
        return self.act { $0.carryBar(deed: act.does, again: again) }
    }

    /// The composer writes to Fleet again, and not to agents.
    func talkToFleetAgain() {
        act { $0.talkToFleetAgain() }
    }

    // MARK: The keyboard

    /// The keyboard came back to it from the composer.
    func tookKeyboard() {
        act { $0.tookKeyboard() }
    }

    func key(typed: String, name: String, withCommand: Bool, repeats: Bool) -> FleetKey {
        act { $0.key(typed: typed, name: name, withCommand: withCommand, repeats: repeats) }
    }

    /// False when there is nothing to let go of.
    func escape() -> Bool {
        act { $0.escape() }
    }

    // MARK: What it says where the pointer rests

    /// A part of a card that says something of its own is there now, from the
    /// card's corner.
    func hold(_ part: FleetTips.Part, of session: String, at place: CGRect) {
        tips.parts[session, default: [:]][part] = place
    }
}

/// Where on the map something is said while the pointer rests there.
struct FleetTips {
    enum Part: Hashable {
        case doing, changed
        case server(Int)
    }

    var hub: FleetSpot?
    var hint: String?
    /// The places of the parts of the cards.
    var parts: [String: [Part: CGRect]] = [:]

    /// The places in the view, what is on top last.
    @MainActor
    func places(on map: FleetMapModel) -> [(place: CGRect, says: String)] {
        let camera = map.camera
        var places: [(CGRect, String)] = []
        if let hub, let hint { places.append((hub.place(under: camera), hint)) }
        for card in map.cards {
            guard let face = map.faces[card.id] else { continue }
            var place = card.spot.place(under: camera)
            // What is under an open card's face says something of its own.
            if let open = card.open { place.size.height = min(place.height, open.face) }
            places.append((place, face.hint))
            for (part, at) in parts[card.id] ?? [:] {
                guard let says = Self.words(of: part, on: face) else { continue }
                places.append((at.offsetBy(dx: place.minX, dy: place.minY), says))
            }
        }
        return places.filter { !$0.1.isEmpty }
    }

    /// Nothing for a part that isn't there any more.
    private static func words(of part: Part, on face: FleetCard) -> String? {
        switch part {
        case .doing: face.lines > 0 ? face.doing : nil
        case .changed: face.changed?.about
        case .server(let index): face.servers.indices.contains(index) ? face.servers[index].about : nil
        }
    }
}

extension FleetSpot {
    /// Where it is in the map's view.
    func place(under camera: FleetCamera) -> CGRect {
        CGRect(x: x + camera.x, y: y + camera.y, width: w, height: h)
    }
}

/// Measures the map's texts for the core. It is asked in the middle of the calls
/// above.
private final class SystemRuler: FleetRuler {
    func head(text: String, isBold: Bool) -> Double {
        width(of: text, in: .systemFont(ofSize: FleetSize.head, weight: isBold ? .semibold : .regular))
    }

    func chip(text: String) -> Double {
        let size = FleetSize.chip
        return width(of: text, in: NSFont(name: Font.geistName(.regular), size: size) ?? .systemFont(ofSize: size))
    }

    private func width(of text: String, in font: NSFont) -> Double {
        (text as NSString).size(withAttributes: [.font: font]).width
    }
}

/// The sizes of the texts that the core places things by.
enum FleetSize {
    /// A project's name, px of the map.
    static let head: CGFloat = 11
    static let chip: CGFloat = 13
}

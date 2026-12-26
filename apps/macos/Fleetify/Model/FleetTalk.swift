import FleetifyCore
import Foundation
import Observation

/// What stands under Fleet's map: the composer, with the bar on it that says who
/// a message goes to, and what was said last between the user and Fleet.
@MainActor
@Observable
final class FleetTalk {
    /// How long the pointer stays on Fleet's line before the last exchange opens,
    /// and is away before it closes. In seconds.
    private static let opens = 0.28
    private static let closes = 0.22
    /// How often git is asked what changed, in seconds.
    private static let asks = 0.5
    /// What is free between the composer and what the map shows.
    static let apart: CGFloat = 14
    /// The least that stays free under the map's panels.
    private static let least: CGFloat = 130

    /// Fleet's session may become another one, which has a composer of its own.
    private(set) var composer: ComposerModel
    /// None before there is an agent on the map, or a word from Fleet.
    private(set) var bar: FleetBar?
    /// What git says of the folder that the selected session works in.
    private(set) var changes = FolderChanges(branch: nil, plus: 0, minus: 0)
    private(set) var peek: Peek?
    /// How high the composer is, with what is free under it.
    private(set) var height: CGFloat = 0
    let welcome: FleetWelcomeModel

    /// The last exchange, over Fleet's line.
    enum Peek {
        /// For as long as the pointer is there.
        case hovered
        case pinned
    }

    @ObservationIgnored private let core: Core
    @ObservationIgnored weak var map: FleetMapModel?
    /// Has the app do for a composer what that can't do itself.
    @ObservationIgnored private var prepare: (ComposerModel) -> Void = { _ in }
    /// Follows the composer. That ends with the map.
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var turning: Task<Void, Never>?
    @ObservationIgnored private var folder: String?
    @ObservationIgnored private var asking: Task<Void, Never>?

    init(core: Core, map: FleetMap) {
        self.core = core
        composer = ComposerModel(core: core.fleetChat(map: map).composer(), isOnMap: true)
        welcome = FleetWelcomeModel(core: core)
    }

    /// Has `prepare` see to each composer, before it shows.
    func prepares(_ prepare: @escaping (ComposerModel) -> Void) {
        self.prepare = prepare
        prepare(composer)
    }

    // MARK: Time

    /// Goes on until the task that calls this is cancelled. After that it is over.
    func follow() async {
        take(composer)
        await welcome.follow()
        following?.cancel()
        turning?.cancel()
        asking?.cancel()
        composer.stopListening()
    }

    private func take(_ next: ComposerModel) {
        following?.cancel()
        next.looked = { [weak self, weak next] in
            if let self, let next, next === composer { composerLooked() }
        }
        next.closesMore = { [weak self] in self?.closePeek() == true }
        composer = next
        following = Task { await next.follow() }
    }

    private func composerLooked() {
        // What was sent may have changed the map, and so does Fleet's first word.
        map?.act { _ in }
        if composer.state.onMap?.isOver == true { goOver() }
        if peek != nil, !hasWord { closePeek() }
    }

    /// Goes on with the composer of the session that is Fleet's by now.
    private func goOver() {
        guard let map else { return }
        let before = composer
        let next = ComposerModel(core: core.fleetChat(map: map.core).composer(), isOnMap: true)
        next.startsFocused = before.hasKeyboard
        prepare(next)
        next.act { $0.takeOver(before: before.core) }
        take(next)
    }

    // MARK: Its place

    /// The map keeps what it shows clear of the composer.
    func setHeight(_ height: CGFloat) {
        guard height != self.height else { return }
        self.height = height
        map?.act { $0.setCovered(covered: height + Self.apart) }
    }

    /// What the map's panels leave free under them.
    var room: CGFloat { max(height, Self.least) + 12 }

    // MARK: The bar

    func show(_ below: FleetBelow) {
        if below.bar != bar { bar = below.bar }
        if bar == nil { closePeek() }
        ask(of: below.bar?.head?.facts?.folder)
    }

    /// Asks git what changed in `folder`, again and again.
    private func ask(of folder: String?) {
        guard folder != self.folder else { return }
        self.folder = folder
        asking?.cancel()
        asking = nil
        changes = FolderChanges(branch: nil, plus: 0, minus: 0)
        guard let folder else { return }
        asking = Task { [weak self, core] in
            repeat {
                let found = await core.changesIn(folder: folder)
                guard !Task.isCancelled, let self else { return }
                if found != changes { changes = found }
            } while await rest(Self.asks)
        }
    }

    // MARK: The last exchange

    /// Whether there is anything to read of it.
    var hasWord: Bool {
        guard let last = composer.state.onMap?.last else { return false }
        return last.asked != nil || last.isWaiting || !last.texts.isEmpty
    }

    /// The pointer came onto Fleet's line or onto what it opened, or left them.
    func hovered(_ isOn: Bool) {
        turning?.cancel()
        turning = Task { [weak self] in
            guard await rest(isOn ? Self.opens : Self.closes), let self, peek != .pinned else { return }
            peek = isOn ? .hovered : nil
        }
    }

    /// The line was pressed: the exchange stays open, or closes.
    func turnPeek() {
        turning?.cancel()
        peek = peek == .pinned ? nil : .pinned
    }

    /// False when it isn't open.
    @discardableResult
    func closePeek() -> Bool {
        turning?.cancel()
        guard peek != nil else { return false }
        peek = nil
        return true
    }
}

/// What Fleet's page says beside the map: the programs that this computer has,
/// that Fleet is free for now, and whether the sessions that are open in other
/// apps should show.
@MainActor
@Observable
final class FleetWelcomeModel {
    @ObservationIgnored private let core: FleetWelcome
    private(set) var now = FleetGreeting(
        programs: nil, isEarly: false, tellsPlan: false, elsewhere: 0, isAnswering: false
    )

    init(core: Core) {
        self.core = core.fleetWelcome()
    }

    func follow() async {
        await withTaskCancellationHandler {
            while let next = await core.next() { now = next }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            core.close()
        }
    }

    /// The user has read that Fleet is free for now.
    func knowPlan() { core.knowPlan() }

    func showElsewhere(_ shows: Bool) { core.showElsewhere(shows: shows) }
}

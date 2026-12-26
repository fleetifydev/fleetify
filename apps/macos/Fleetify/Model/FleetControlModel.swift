import AppKit
import FleetifyCore
import Observation

/// The control centre while it is open (`fleet/fleet-island-panel.tsx`): one
/// list at a time beside the picked row's details, all of it at hand from its
/// search field. The core makes what it shows, and does what is pressed.
@MainActor
@Observable
final class FleetControlModel {
    /// Where something is typed in it.
    enum Field: Hashable {
        case search, cap, rules
    }

    /// How long after a change on the map it is looked at, as the map changes
    /// with every frame that it moves by, and how often the times on it are. In
    /// seconds.
    private static let looks = 0.1
    private static let ticks = 1.0

    private(set) var desk: FleetDesk
    private(set) var foot: FleetFoot
    /// How the agent works whose details show.
    private(set) var tiles: FleetTilesModel?
    /// Counts how often something else was listed or picked. It shows from its
    /// top then.
    private(set) var turns = 0
    /// Counts how often the search field was to have the keyboard.
    private(set) var calls = 0

    /// What is searched for.
    var query = "" {
        didSet { if query != oldValue { typed() } }
    }

    /// `FLEET.md` as its editor has it, once it is read.
    var rules: String? {
        didSet { if oldValue != nil, let rules, rules != oldValue { wrote(rules) } }
    }

    /// The field that has the keyboard.
    private(set) var field: Field?

    /// It stays open from now on, or closes.
    @ObservationIgnored var hold: () -> Void = {}
    @ObservationIgnored var close: () -> Void = {}
    /// Where its other fields are in the window.
    @ObservationIgnored var places: [Field: CGRect] = [:]

    @ObservationIgnored private let core: FleetControl
    @ObservationIgnored private weak var map: FleetMapModel?
    /// All that is in the search field is to be selected once that has the
    /// keyboard.
    @ObservationIgnored private var selectsAll = false
    /// Where the pointer was when a row or an action last heard of it.
    @ObservationIgnored private var pointer = NSEvent.mouseLocation
    @ObservationIgnored private var looking: Task<Void, Never>?
    @ObservationIgnored private var following: Task<Void, Never>?
    @ObservationIgnored private var isOver = false

    init(core: Core, map: FleetMapModel) {
        self.core = core.fleetControl(map: map.core)
        self.map = map
        foot = self.core.foot()
        desk = FleetDesk(
            tabs: [], section: .overview, results: nil, nothing: "", groups: [], picked: nil, blocks: [],
            acts: [], act: nil, isAtActs: false, hints: []
        )
        look()
        following = Task { [weak self] in await self?.follow() }
    }

    /// It was closed.
    func end() {
        isOver = true
        looking?.cancel()
        following?.cancel()
        core.close()
        map?.act { _ in }
    }

    // MARK: What it shows

    private func follow() async {
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.followCore() }
            group.addTask { await self.tick() }
        }
    }

    private func followCore() async {
        await withTaskCancellationHandler {
            while await core.next() { look() }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            core.close()
        }
    }

    private func tick() async {
        while await rest(Self.ticks) { look() }
    }

    /// Something changed on the map.
    func mapChanged() {
        guard !isOver else { return }
        let now = core.foot()
        if now != foot { foot = now }
        guard looking == nil else { return }
        looking = Task { [weak self] in
            guard await rest(Self.looks) else { return }
            self?.looking = nil
            self?.look()
        }
    }

    private func look() {
        guard !isOver else { return }
        if let new = act({ $0.look() }) {
            desk = new
            takeControls()
        }
        if rules == nil { rules = core.rules() }
    }

    /// Does something in it, which may change the map too.
    @discardableResult
    private func act<Result>(_ what: (FleetControl) -> Result) -> Result {
        map?.act { _ in what(core) } ?? what(core)
    }

    private func takeControls() {
        guard let controls = Self.controls(in: desk.blocks) else {
            settle()
            tiles = nil
            return
        }
        if let tiles, tiles.isOf(controls) { return tiles.take(controls) }
        settle()
        tiles = FleetTilesModel(core: core, controls: controls)
    }

    private static func controls(in blocks: [FleetDeskBlock]) -> FleetDeskControls? {
        for block in blocks {
            switch block {
            case .controls(let controls): return controls
            case .part(let part):
                if let controls = controls(in: part.blocks) { return controls }
            default: break
            }
        }
        return nil
    }

    /// Keeps the budget that is typed, before its field goes.
    func settle() {
        tiles?.setCap()
    }

    /// Something else is listed, or picked.
    private func changed() {
        turns += 1
        look()
    }

    /// Whether the picked row is one that the user went to.
    var hasPick: Bool { core.hasPick() }

    // MARK: Its fields

    /// Gives the keyboard to its search field.
    func focus() {
        if field != .search { calls += 1 }
    }

    /// The same, with all that is in the field selected.
    func search() {
        selectsAll = true
        if field == .search { select() } else { calls += 1 }
    }

    /// `field` has the keyboard now, or no longer has it. Another one may have
    /// got it before this one says that it lost it.
    func setFocus(_ isOn: Bool, of field: Field) {
        if isOn { focused(field) } else if self.field == field { focused(nil) }
    }

    private func focused(_ field: Field?) {
        guard field != self.field, !isOver else { return }
        let was = self.field
        self.field = field
        tiles?.isTyping = field == .cap
        if was == .cap { settle() }
        guard let field else { return }
        hold()
        // AppKit selects it all first.
        if field == .search { Task { select() } }
    }

    private func select() {
        let isAll = selectsAll
        selectsAll = false
        guard field == .search, let editor = NSApplication.shared.keyWindow?.firstResponder as? NSTextView else {
            return
        }
        if isAll || query.isEmpty { return editor.selectAll(nil) }
        editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
    }

    private func typed() {
        let isControl = CharacterSet.controlCharacters.contains
        if query.unicodeScalars.contains(where: isControl) {
            query = String(String.UnicodeScalarView(query.unicodeScalars.filter { !isControl($0) }))
            return
        }
        let query = query
        if act({ $0.search(query: query) }) { changed() }
    }

    /// A press on it leaves the keyboard to its search, unless another of its
    /// fields takes it.
    func pressed(at point: CGPoint) {
        if !places.values.contains(where: { $0.contains(point) }) { focus() }
    }

    // MARK: What the user does

    func go(to section: FleetDeskSection) {
        act { $0.go(section: section) }
        wentToSection()
    }

    private func wentToSection() {
        query = ""
        focus()
        changed()
    }

    /// The pointer is over a row, or something moved under it.
    func pointed(at row: FleetDeskRow) {
        guard hasMoved(), row.id != desk.picked else { return }
        // Another row takes away the field that is typed in, and what is typed
        // next would be the map's keys.
        guard field == nil || field == .search else { return }
        pick(row)
    }

    func pointed(atAct nth: Int) {
        guard hasMoved(), desk.isAtActs, desk.act != UInt32(nth) else { return }
        act { $0.goToAct(nth: UInt32(nth)) }
        look()
    }

    private func hasMoved() -> Bool {
        let now = NSEvent.mouseLocation
        defer { pointer = now }
        return now != pointer
    }

    private func pick(_ row: FleetDeskRow) {
        if act({ $0.pick(row: row.id) }) { changed() }
    }

    func click(_ row: FleetDeskRow, isAgain: Bool) {
        pick(row)
        act { $0.leaveActs() }
        focus()
        if isAgain { follow(act { $0.dive() }) } else { look() }
    }

    func press(act nth: Int) {
        follow(act { $0.press(nth: UInt32(nth)) })
    }

    func go(toAgent id: String) {
        follow(act { $0.goTo(sessionId: id) })
    }

    func press(foot button: FleetFootButton) {
        act { $0.pressFoot(button: button) }
    }

    /// Does what is left to the app.
    private func follow(_ outcome: FleetDeskOutcome) {
        let map = map
        if outcome.closes { close() }
        if let errand = outcome.errand { map?.run(errand) }
        look()
    }

    // MARK: `FLEET.md`

    private func wrote(_ text: String) {
        core.writeRules(text: text)
        look()
    }

    // MARK: The keyboard

    /// Whether it did something with a key, which then goes no further. `typedIn`
    /// is the field that has the keyboard, which may be one of another view.
    func takes(_ event: NSEvent, _ key: String, _ held: NSEvent.ModifierFlags, typedIn editor: NSTextView?) -> Bool {
        if held == .command, key == "k" || key == "f" {
            search()
            return true
        }
        let isEscape = event.keyCode == 53 && held.isEmpty
        guard let editor else {
            if isEscape { close() }
            return isEscape
        }
        switch field {
        case .search: return takes(event, key, held, inSearch: editor)
        case .rules:
            // What is written stays.
            if isEscape { focus() } else if key == "s", held == .command { save() } else { return false }
            return true
        case .cap:
            if isEscape { close() }
            return isEscape
        case nil: return false
        }
    }

    private func save() {
        core.saveRules()
        look()
    }

    private func takes(
        _ event: NSEvent, _ key: String, _ held: NSEvent.ModifierFlags, inSearch editor: NSTextView
    ) -> Bool {
        if held == .command, let nth = Int(key), desk.tabs.indices.contains(nth - 1) {
            go(to: desk.tabs[nth - 1].section)
            return true
        }
        switch event.keyCode {
        case 48 where held.isEmpty || held == .shift:
            act { $0.goBy(steps: held == .shift ? -1 : 1) }
            wentToSection()
        case 36 where held.isEmpty || held == .command, 76 where held.isEmpty || held == .command:
            // A key that is held down answers once.
            if !event.isARepeat { follow(act { $0.enter(dives: held == .command) }) }
        case 125 where held.isEmpty: step(1)
        case 126 where held.isEmpty: step(-1)
        case 124 where held.isEmpty:
            let end = NSRange(location: (editor.string as NSString).length, length: 0)
            let isAtEnd = editor.selectedRange() == end
            guard act({ $0.further(ends: isAtEnd) }) else { return false }
            look()
        case 123 where held.isEmpty:
            guard act({ $0.nearer() }) else { return false }
            look()
        case 53 where held.isEmpty: stepBack()
        default: return false
        }
        return true
    }

    /// Picks the row that is this many further, or the action.
    private func step(_ by: Int32) {
        if act({ $0.step(by: by) }) { changed() } else { look() }
    }

    /// One step back: from the actions, then from the search, then out.
    private func stepBack() {
        switch act({ $0.stepBack() }) {
        case .acts: look()
        case .search:
            query = ""
            changed()
        case .desk: close()
        }
    }
}

// MARK: How an agent works

/// What an agent may do without asking, its effort and its budget, to change
/// them (`fleet/card-controls.tsx`).
@MainActor
@Observable
final class FleetTilesModel {
    /// How long it says how a change went, in seconds.
    private static let noteStays = 3.2

    struct Note: Equatable {
        let text: String
        let isBad: Bool
        let nth: Int
    }

    /// Nothing to pick from where the agent has no such modes.
    let mode: Choices?
    let effort: Choices
    private(set) var controls: FleetDeskControls
    private(set) var note: Note?
    /// The most it may spend, as it is typed.
    var cap: String {
        didSet {
            let number = cap.filter { $0.isASCII && $0.isNumber || $0 == "." }
            if number != cap { cap = number }
        }
    }

    /// The field of the budget has the keyboard.
    @ObservationIgnored var isTyping = false

    @ObservationIgnored private let core: FleetControl
    /// The most it may spend, as far as that is known.
    @ObservationIgnored private var limit: Double?
    /// The one that is on its way, which may be none.
    @ObservationIgnored private var capping: (limit: Double?, nth: Int)?
    @ObservationIgnored private var cappings = 0
    /// How many changes are on their way. Each waits for the one before.
    @ObservationIgnored private var underway = 0
    @ObservationIgnored private var last: Task<Void, Never>?
    @ObservationIgnored private var notes = 0
    @ObservationIgnored private var noting: Task<Void, Never>?

    init(core: FleetControl, controls: FleetDeskControls) {
        self.core = core
        self.controls = controls
        limit = controls.limit
        cap = fleetLimit(limit: controls.limit)
        let options = { (of: [FleetDeskOption]) in of.map { Choices.Option(id: $0.id, name: $0.label) } }
        mode = controls.modes.isEmpty
            ? nil : Choices("Permissions", options(controls.modes), picked: controls.mode)
        effort = Choices("Effort", options(controls.efforts), picked: controls.effort)
        mode?.changed = { [weak self] in self?.setMode($0) }
        effort.changed = { [weak self] in self?.setEffort($0) }
    }

    /// Whether these are of the same agent, with the same to pick from.
    func isOf(_ controls: FleetDeskControls) -> Bool {
        self.controls.id == controls.id && self.controls.modes == controls.modes
    }

    /// Takes how the agent works now.
    func take(_ controls: FleetDeskControls) {
        guard controls != self.controls else { return }
        let isNewLimit = controls.limit != self.controls.limit
        self.controls = controls
        if isNewLimit {
            limit = controls.limit
            if !isTyping { cap = fleetLimit(limit: limit) }
        }
        showValues()
    }

    private func showValues() {
        if let picked = controls.mode { mode?.show(picked) }
        effort.show(controls.effort)
    }

    // MARK: What the user changes

    private func setMode(_ picked: String) {
        guard picked != controls.mode else { return }
        guard underway == 0 else { return showValues() }
        let name = controls.modes.first { $0.id == picked }?.label ?? picked
        let (core, id) = (core, controls.id)
        change("Permissions: \(name)") { await core.setMode(sessionId: id, mode: picked) }
    }

    private func setEffort(_ picked: String) {
        guard picked != controls.effort else { return }
        guard underway == 0 else { return showValues() }
        let name = controls.efforts.first { $0.id == picked }?.label ?? picked
        let (core, id) = (core, controls.id)
        change("Effort: \(name)") { await core.setEffort(sessionId: id, level: picked) }
    }

    /// Sets the budget that is typed, if that is another one.
    func setCap() {
        var typed: Double?
        if !cap.isEmpty {
            guard let number = Double(cap), number.isFinite, number > 0 else { return }
            typed = number
        }
        let new = typed
        guard new != (capping.map { $0.limit } ?? limit) else { return }
        cappings += 1
        let nth = cappings
        capping = (new, nth)
        let (core, id) = (core, controls.id)
        let written = cap
        let says = new.map { "Cap set to $\(fleetLimit(limit: $0))" } ?? "No cap"
        change(says) {
            await core.setLimit(sessionId: id, limit: new)
        } then: { [self] isSet in
            if isSet { limit = new }
            // Another one may have been typed since.
            guard capping?.nth == nth else { return }
            capping = nil
            if !isSet, !isTyping, cap == written { cap = fleetLimit(limit: limit) }
        }
    }

    /// Changes something once the change before it is done, whether this still
    /// shows then or not.
    private func change(
        _ says: String,
        _ change: @escaping @MainActor () async -> String?,
        then: @escaping @MainActor (Bool) -> Void = { _ in }
    ) {
        underway += 1
        let before = last
        last = Task {
            await before?.value
            let why = await change()
            underway -= 1
            then(why == nil)
            say(why ?? says, isBad: why != nil)
            // What couldn't be changed shows as it is.
            if why != nil { showValues() }
        }
    }

    private func say(_ text: String, isBad: Bool) {
        notes += 1
        note = Note(text: text, isBad: isBad, nth: notes)
        noting?.cancel()
        noting = Task { [weak self] in
            guard await rest(Self.noteStays) else { return }
            self?.note = nil
        }
    }
}

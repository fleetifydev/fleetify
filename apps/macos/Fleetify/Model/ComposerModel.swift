import AVFoundation
import AppKit
import FleetifyCore
import Observation
import UniformTypeIdentifiers

/// The composer of a chat as a window shows it: a copy of the core's, and what
/// is open over it. The core has the text; its field follows that.
@MainActor
@Observable
final class ComposerModel {
    @ObservationIgnored let core: Composer
    /// It is the one of Fleet's own chat, under its map or on a page.
    @ObservationIgnored let isOnMap: Bool
    /// Its field gets the keyboard as it comes into the window.
    @ObservationIgnored var startsFocused: Bool

    private(set) var state: ComposerState
    private(set) var choices: ComposerChoices
    /// What the field holds.
    private(set) var text = ""
    @ObservationIgnored private(set) var caret = 0

    /// What is open over the composer, at most one.
    private(set) var open: Open?
    /// The card over the mark while it is open, and how often the user was here
    /// lately, as it was when it opened.
    private(set) var card: PresenceCard?
    private(set) var lately: PresenceCardLately?
    /// The provider whose models the run panel shows, and which of its rows is
    /// open.
    var group: String?
    var row: RunRow?
    /// The field for the name of another base shows, and what is in it.
    private(set) var namesBase = false
    var newBase = ""

    /// Files are held over the unit, or over the field in it.
    var isOverUnit = false
    var isOverField = false
    var isDropping: Bool { isOverUnit || isOverField }
    /// The pointer or the keyboard is on the button at the end, or on its arrow.
    var isNearMic = false
    /// How much of the row the button of the servers takes, where there is one.
    var serversWidth: CGFloat = 0
    /// The same of those of the sandbox and of the tools.
    var sandboxWidth: CGFloat = 0
    var toolsWidth: CGFloat = 0
    /// Counts how often the keys went to another row of what is picked from.
    private(set) var steps = 0

    /// Does what the core can't.
    @ObservationIgnored var tells: (ComposerEffect) -> Void = { _ in }
    /// Shows the user the switch for the modes that never ask.
    @ObservationIgnored var leadsToBypass: () -> Void = {}
    /// It was looked at anew.
    @ObservationIgnored var looked: () -> Void = {}
    /// Closes what is open beside it. False when nothing is.
    @ObservationIgnored var closesMore: () -> Bool = { false }
    /// Where it stands, which decides what the keys that aren't typed do.
    @ObservationIgnored var stands: () -> Stands = { .page }
    /// Whether it is there without being seen. The keyboard doesn't get to it then.
    @ObservationIgnored var isHidden: () -> Bool = { false }
    /// Whether something is open over the page that has the keyboard then.
    @ObservationIgnored var isUnderDialog: () -> Bool = { false }
    /// The field gets the keyboard once the dialog is closed.
    @ObservationIgnored private var waitsForKeyboard = false
    @ObservationIgnored weak var field: ComposerTextView?
    @ObservationIgnored weak var mark: PresenceMarkView?
    /// Where these are in the window.
    @ObservationIgnored var openFrame = CGRect.zero
    @ObservationIgnored var openerFrame = CGRect.zero
    @ObservationIgnored var runsWithFrame = CGRect.zero
    /// The other button that says what runs the next message, under Fleet's map.
    @ObservationIgnored var chipFrame = CGRect.zero
    @ObservationIgnored var branchesFrame = CGRect.zero
    @ObservationIgnored var pullFrame = CGRect.zero
    @ObservationIgnored var checksFrame = CGRect.zero
    @ObservationIgnored var mergeFrame = CGRect.zero
    @ObservationIgnored var makingFrame = CGRect.zero
    @ObservationIgnored var place = CGRect.zero
    /// How far the wheel turned since it last changed the effort.
    @ObservationIgnored private var turned: CGFloat = 0
    /// Asks macOS whether the app may listen.
    @ObservationIgnored private var asks: Task<Void, Never>?
    @ObservationIgnored private var pictures: [UInt64: NSImage?] = [:]

    enum Open: Equatable {
        case attach, more, microphones, run
        /// What the agent does and did.
        case agent
        /// The servers whose tools it gets.
        case servers
        /// What the agent's commands can reach, and the rules for its tools.
        case sandbox, tools
        /// How Fleet works, under its map.
        case mode
        /// The menus of the row over a composer whose session isn't started yet.
        case source, branches, history
        /// Those of the branches that a session works on.
        case workBranches
        /// The open pull requests, the checks of the one that shows, and whether
        /// that is to be merged.
        case pulls, checks, merging(UInt64)
        /// Whether one is to be made, and how else that can be done.
        case making, moreMaking
    }

    enum Stands {
        /// On the page of a chat, whose keys are its own.
        case page
        /// Under Fleet's map, which has them.
        case map
        /// On a page in front of the map. Escape only leads out of that.
        case front
    }

    enum RunRow {
        case permissions, effort, usage
    }

    init(core: Composer, isOnMap: Bool = false) {
        self.core = core
        self.isOnMap = isOnMap
        startsFocused = !isOnMap
        state = core.look()
        choices = core.choices()
        // A message that was refused while the chat was closed is there already.
        if let written = state.written { (text, caret) = (written.text, written.caret) }
    }

    // MARK: What the core tells

    /// Follows the composer until the task that calls this is cancelled. That
    /// goes on without a window: a queued message goes out when its turn comes.
    func follow() async {
        let updates = core.subscribe()
        look()
        await withTaskCancellationHandler {
            while await updates.next() { look() }
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    private func look() {
        let next = core.look()
        if let written = next.written {
            (text, caret) = (written.text, written.caret)
            field?.show(written.text, caret: written.caret)
            if !written.text.isEmpty { mark?.stir() }
        }
        if next.choicesNumber != state.choicesNumber { choices = core.choices() }
        if next != state { state = next }
        // What was picked is done.
        if open == .workBranches, next.place?.menu == nil { close() }
        // What it is about is gone.
        let pulls = next.place?.pulls
        if open == .pulls, pulls?.chip == nil { close() }
        if open == .checks, pulls?.cluster?.checks == nil { close() }
        if case .merging(let number) = open {
            let cluster = pulls?.cluster
            if cluster?.number != number || cluster?.button.canPress != true { close() }
        }
        if open == .making || open == .moreMaking, pulls?.making?.button.canPress != true { close() }
        // The agents that are written to have their own models, and Fleet's mode
        // isn't theirs.
        if next.onMap?.hasTarget == true, open == .run || open == .mode { open = nil }
        for effect in next.effects { tells(effect) }
        lookAtCard()
        looked()
    }

    /// Has the card, while it is open, say what the agent did since.
    private func lookAtCard() {
        guard open == .agent, let lately else { return }
        let next = core.card(lately: lately)
        if next != card { card = next }
    }

    /// Has the core do something, which shows at once.
    @discardableResult
    func act<Answer>(_ action: (Composer) -> Answer) -> Answer {
        let answer = action(core)
        look()
        return answer
    }

    // MARK: The field

    /// The user changed what the field holds, or moved the caret.
    func typed(_ text: String, caret: Int) {
        guard text != self.text || caret != self.caret else { return }
        if text != self.text { mark?.stir() }
        (self.text, self.caret) = (text, caret)
        act { $0.typed(text: text, caret: caret) }
    }

    func arrow(up: Bool) -> Bool {
        let isPicking = state.picking != nil
        let isDone = act { $0.arrow(up: up) }
        if isPicking { steps += 1 }
        return isDone
    }

    /// Puts words where the caret is, and the keyboard there.
    func putIn(_ words: String) {
        act { $0.putIn(words: words) }
        focus()
    }

    /// Gives the field the keyboard, or once no dialog has it any more.
    func focus() {
        waitsForKeyboard = isUnderDialog()
        if !waitsForKeyboard { field?.focus() }
    }

    var hasKeyboard: Bool {
        guard let field, let window = field.window else { return false }
        return window.firstResponder === field
    }

    /// Whether there is something in it that the user would miss.
    var holdsSomething: Bool {
        !text.isEmpty || !state.files.isEmpty || state.queued != nil
            || state.dictation.mic.map { $0.does != .rests } == true
    }

    /// Something takes the whole window. The field gets the keyboard back after
    /// it, if it has it now.
    func givesKeyboardAway() {
        guard hasKeyboard else { return }
        waitsForKeyboard = true
        field?.window?.makeFirstResponder(nil)
    }

    /// A dialog closed, or the field shows again.
    func dialogClosed() {
        if waitsForKeyboard { focus() }
    }

    // MARK: What is open

    func turn(_ what: Open) {
        if open == what { close() } else { show(what) }
    }

    func show(_ what: Open) {
        open = what
        if what == .run {
            (group, row) = (choices.group, nil)
            act { $0.refreshModels() }
        }
        if what == .microphones { core.lookForMicrophones() }
        if what == .agent {
            let lately = core.lately()
            (self.lately, card) = (lately, core.card(lately: lately))
        }
    }

    /// Closes what is open. False when nothing is.
    @discardableResult
    func close() -> Bool {
        guard let was = open else { return false }
        open = nil
        if was == .workBranches {
            act { $0.closeBranches() }
            leaveBase()
        }
        return true
    }

    /// Opens the menu of a branch, or closes it.
    func turnBranches(_ side: BranchSide) {
        if open == .workBranches, state.place?.menu?.side == side {
            close()
            return
        }
        namesBase = false
        act { $0.openBranches(side: side) }
        open = .workBranches
    }

    func nameBase() { (namesBase, newBase) = (true, "") }

    func pinBase() { act { $0.pinBase(name: newBase) } }

    /// Takes the field for another base away, and the keyboard from it. False
    /// when there is none.
    @discardableResult
    func leaveBase() -> Bool {
        guard namesBase else { return false }
        namesBase = false
        focus()
        return true
    }

    /// Puts something to ask in the field, for the user to send.
    func ask(_ words: String) {
        pick { act { $0.write(text: words) } }
        focus()
    }

    /// Closes the menu and does what was picked in it.
    func pick(_ action: () -> Void) {
        close()
        action()
    }

    /// A press somewhere in the window. The button that opened something closes
    /// it itself.
    func pressed(at point: CGPoint) {
        guard open != nil, !openFrame.contains(point), !openerFrame.contains(point) else { return }
        if open == .run, isOnMap, runsWithFrame.contains(point) { return }
        close()
    }

    /// Whether something that opened over it is at a point of the window.
    func isOver(_ point: CGPoint) -> Bool {
        (open != nil || state.picking != nil) && openFrame.contains(point)
    }

    /// The wheel turned over the window. True where it changed the effort.
    func scrolled(_ event: NSEvent, at point: CGPoint) -> Bool {
        let isOnChip = chipFrame.contains(point)
        guard isOnChip || runsWithFrame.contains(point), !isOver(point) else { return false }
        let way = event.scrollingDeltaY
        guard way != 0 else { return true }
        // A wheel turns in steps; fingers move without any, and roll on.
        if event.hasPreciseScrollingDeltas {
            guard event.momentumPhase.isEmpty else { return true }
            if event.phase == .began || turned * way < 0 { turned = 0 }
            turned += way
            guard abs(turned) >= (isOnChip ? 40 : 20) else { return true }
            turned = 0
        }
        act { $0.turnEffort(up: way > 0) }
        return true
    }

    // MARK: Dictation

    static let arrowWidth: CGFloat = 14

    /// Whether there is a dictation to pick a microphone for.
    var hasArrow: Bool {
        guard let mic = state.dictation.mic else { return false }
        return mic.does != .listens
    }

    /// How wide the arrow is that picks one.
    var arrow: CGFloat { hasArrow && (open == .microphones || isNearMic) ? Self.arrowWidth : 0 }

    /// The microphone's button was pressed.
    func dictate() {
        guard state.dictation.mic?.does == .rests else { return act { $0.dictate() } }
        asks?.cancel()
        // Without the user's yes macOS lets the app listen to silence.
        asks = Task {
            let isAllowed = await AVCaptureDevice.requestAccess(for: .audio)
            // An earlier press may have been let through meanwhile: another one
            // would end what it began.
            guard !Task.isCancelled, state.dictation.mic?.does == .rests else { return }
            act { isAllowed ? $0.dictate() : $0.cantListen() }
        }
    }

    /// Closes the microphone and forgets what it heard: the chat or its window
    /// goes away.
    func stopListening() {
        asks?.cancel()
        act { $0.stopListening() }
    }

    // MARK: Files

    /// Asks the user for files to send.
    func askForFiles() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.begin { [weak self] answer in
            if answer == .OK { self?.attach(panel.urls) }
        }
    }

    /// Adds files. What is no file, a page's address say, is left out.
    func attach(_ files: [URL]) {
        let paths = files.filter(\.isFileURL).map { $0.path(percentEncoded: false) }
        if !paths.isEmpty { core.attach(paths: paths) }
    }

    /// Adds the images that are in the clipboard. False when there are none.
    func pasteImages() -> Bool {
        let clipboard = NSPasteboard.general
        let images: [NSPasteboard.ReadingOptionKey: Any] = [
            .urlReadingFileURLsOnly: true,
            .urlReadingContentsConformToTypes: [UTType.image.identifier],
        ]
        if let files = clipboard.readObjects(forClasses: [NSURL.self], options: images) as? [URL], !files.isEmpty {
            attach(files)
            return true
        }
        // The picture that comes with another file is only its icon.
        guard !clipboard.canReadObject(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) else {
            return false
        }
        if let image = clipboard.data(forType: .png) {
            core.attachImage(mediaType: "image/png", bytes: image)
            return true
        }
        guard
            let image = clipboard.data(forType: .tiff),
            let png = NSBitmapImageRep(data: image)?.representation(using: .png, properties: [:])
        else { return false }
        core.attachImage(mediaType: "image/png", bytes: png)
        return true
    }

    /// What an attached image looks like.
    func picture(_ file: ComposerFile) -> NSImage? {
        if let known = pictures[file.number] { return known }
        let picture = core.picture(file: file.number).flatMap { readPicture(in: $0) }
        pictures[file.number] = .some(picture)
        return picture
    }

    // MARK: Questions

    /// What the field for the user's own answer holds.
    var ownAnswer: String {
        get { state.question?.own?.text ?? "" }
        set { act { $0.writeAnswer(words: newValue) } }
    }

    /// Goes on with the user's own answer, if there is one.
    func goOnWithOwnAnswer() {
        guard !ownAnswer.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        act { $0.nextQuestion() }
    }

    // MARK: Keys

    /// Whether the composer did something with a key before the field has it.
    /// `typedIn` is what the keyboard is in.
    func takes(_ event: NSEvent, _ key: String, _ held: NSEvent.ModifierFlags, typedIn: NSTextView?) -> Bool {
        let isHere = typedIn != nil && typedIn === field
        let stands = stands()
        if stands != .page, event.keyCode == 53, held.isEmpty {
            return letsGo(typedIn, isHeld: event.isARepeat, stops: stands == .map)
        }
        if stands == .map, !holds(typedIn) { return false }
        if event.keyCode == 53, held.isEmpty {
            // Held, it closes what is open but doesn't go on to stop the agent.
            if event.isARepeat || act({ $0.dismiss() }) || close() || act({ $0.stop() }) { return true }
            // From a field it never leads out of the chat.
            return typedIn != nil
        }
        guard held.contains(.command) else { return false }
        if event.keyCode == 36 || event.keyCode == 76 {
            guard held == .command || held == [.command, .shift] else { return false }
            if event.isARepeat { return true }
            // In a field elsewhere it is that one's.
            if typedIn == nil || isHere, state.permission != nil {
                return act { $0.allow(always: held.contains(.shift)) }
            }
            guard held == .command else { return false }
            if isHere {
                act { $0.enter() }
            } else if typedIn != nil, state.question?.own?.isLong == true {
                goOnWithOwnAnswer()
            } else {
                return false
            }
            return true
        }
        if key == "i", held == .command, isHere {
            if !event.isARepeat { act { $0.enhance() } }
            return true
        }
        return false
    }

    /// Whether the user writes in it, in its field or in one that answers a
    /// question.
    func holds(_ typedIn: NSTextView?) -> Bool {
        guard let typedIn else { return false }
        if typedIn === field { return true }
        guard state.question?.own != nil, let whole = typedIn.window?.contentView?.bounds.height else { return false }
        let at = typedIn.convert(typedIn.bounds, to: nil)
        return place.contains(CGPoint(x: at.midX, y: whole - at.midY))
    }

    /// Escape under Fleet's map, or in front of it, where it `stops` nobody.
    /// False when nothing is left to let go of: from the field the keyboard goes
    /// back to the map then.
    private func letsGo(_ typedIn: NSTextView?, isHeld: Bool, stops: Bool) -> Bool {
        let isHere = holds(typedIn)
        if isHere, act({ $0.dismiss() }) { return true }
        if close() || closesMore() { return true }
        guard isHere else { return false }
        return isHeld || stops && act { $0.stop() }
    }
}

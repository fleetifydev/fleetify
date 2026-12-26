import FleetifyCore
import Observation

/// What is asked about a session beside its chat (`lib/side-chat.ts`). The core
/// keeps it, for as long as the user is signed in.
@MainActor
@Observable
final class SideChatModel {
    let session: String
    private(set) var turns: [SideTurn]
    /// What is written in the field.
    var text = ""
    /// How often the keyboard was asked for in the field.
    private(set) var calls = 0
    /// The field gets the keyboard as it appears.
    @ObservationIgnored var startsFocused = false
    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let scroll = PageScroll()
    @ObservationIgnored private let app: Core
    @ObservationIgnored private var core: SideChat
    /// `core` was followed until the view closed.
    @ObservationIgnored private var isOver = false

    init(core: Core, session: String) {
        (app, self.session) = (core, session)
        let own = core.sideChat(sessionId: session)
        self.core = own
        turns = own.turns()
        texts.scroll = { [weak self] in self?.scroll.move(by: $0) }
        texts.order = { [weak self] in self?.order() ?? [:] }
    }

    var isAsking: Bool { turns.contains { $0.state == .asking } }

    /// The field's text. A field that is closed has none.
    var written: String? {
        get { text }
        set { if let newValue { text = newValue } }
    }

    static func question(_ turn: SideTurn) -> String { "question \(turn.id)" }
    static func answer(_ turn: SideTurn) -> String { "answer \(turn.id)" }

    private func order() -> [String: Int] {
        let parts = turns.flatMap { [Self.question($0), Self.answer($0)] }
        return Dictionary(uniqueKeysWithValues: zip(parts, 0...))
    }

    /// Goes on until the task that calls this is cancelled, as when the view
    /// closes. It can be called again.
    func follow() async {
        if isOver { core = app.sideChat(sessionId: session) }
        isOver = true
        let core = core
        await withTaskCancellationHandler {
            repeat { catchUp() } while await core.next()
        } onCancel: {
            core.close()
        }
    }

    private func catchUp() {
        let next = core.turns()
        guard next != turns else { return }
        turns = next
        scroll.isGrowing = isAsking
        if !scroll.isAway { scroll.goToEnd() }
    }

    func focus() {
        calls += 1
        startsFocused = true
    }

    /// The keyboard goes to the field, which shows.
    func focusField() { calls += 1 }

    func send() { ask(text) }

    func ask(_ question: String) {
        guard core.ask(question: question) else { return }
        text = ""
        calls += 1
        catchUp()
        scroll.goToEnd()
    }

    func stop() {
        core.stop()
        catchUp()
    }

    func clear() {
        core.clear()
        calls += 1
        catchUp()
    }
}

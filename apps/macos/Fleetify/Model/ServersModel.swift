import FleetifyCore
import Observation

/// The user's servers, and ssh's questions while the app connects to them.
/// They are followed from the start: a question comes up over whatever shows.
@MainActor
@Observable
final class ServersModel {
    private(set) var now: ServersState
    @ObservationIgnored private let updates: ServersUpdates
    @ObservationIgnored private let core: Core
    /// Is told of the question to ask, once that is another one.
    @ObservationIgnored var asks: (ServerQuestion?) -> Void = { _ in }

    init(core: Core) {
        self.core = core
        updates = core.servers()
        now = updates.now()
    }

    /// Follows them until the task that calls this is cancelled.
    func follow() async {
        // The window may close and open again, which takes another one. What
        // changes from here on ends its wait, so that nothing is missed.
        let updates = core.servers()
        look()
        await withTaskCancellationHandler {
            while await updates.next() { look() }
        } onCancel: {
            updates.close()
        }
    }

    /// Takes what is known now. A change is known as soon as it returns.
    func look() {
        let before = now.question?.id
        let now = updates.now()
        if now != self.now { self.now = now }
        if now.question?.id != before { asks(now.question) }
    }

    /// Has the list read again.
    func read() { core.readServers() }

    subscript(id: String) -> RemoteServer? { now.servers.first { $0.id == id } }

    /// Asks a question of ssh's now, not the one that came first.
    func open(question id: String) {
        core.openServerQuestion(id: id)
        look()
    }

    /// The answer goes to the core at once and is kept nowhere. `nil` cancels
    /// what asks for it.
    func answer(_ id: String, _ answer: String?) {
        core.answerServerQuestion(id: id, answer: answer)
        look()
    }
}

extension Dialog {
    /// Puts a question of ssh's to the user (`remote/remote-prompt-dialog.tsx`).
    convenience init(_ question: ServerQuestion, answer: @escaping (String?) -> Void) {
        switch question.asks {
        case .trust(let asks, let name, let key):
            self.init(
                title: "Trust this server?",
                message: asks,
                agree: "Trust and connect",
                ssh: Ssh(key: key.isEmpty ? nil : key, keyName: name, cancelled: { answer(nil) })
            ) { _ in answer("yes") }
        case .answer(let title, let asks, let isSecret, let note):
            self.init(
                title: title,
                message: asks,
                agree: "Connect",
                field: "",
                ssh: Ssh(isSecret: isSecret, note: note, cancelled: { answer(nil) })
            ) { answer($0) }
        }
    }
}

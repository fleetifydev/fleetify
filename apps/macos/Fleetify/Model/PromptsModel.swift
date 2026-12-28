import FleetifyCore
import Observation

/// The saved prompts, while the user picks one to send.
@MainActor
@Observable
final class PromptsModel: PageForm {
    var typed = "" {
        didSet {
            guard typed != oldValue else { return }
            core.find(typed: typed)
            catchUp()
            reveals += 1
        }
    }
    private(set) var look: PromptsLook
    /// Goes up each time that the lit row is to be brought in sight.
    private(set) var reveals = 0

    @ObservationIgnored private let core: PromptPicker
    @ObservationIgnored private let composer: ComposerModel
    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private var isOpen = true

    init(composer: ComposerModel, closed: @escaping () -> Void) {
        (self.composer, self.closed) = (composer, closed)
        core = composer.core.prompts()
        look = core.look()
    }

    /// Reads them, once the dialog shows.
    func read() async {
        await core.read()
        catchUp()
    }

    private func catchUp() {
        let next = core.look()
        if next != look { look = next }
    }

    func step(down: Bool) {
        core.step(down: down)
        catchUp()
        reveals += 1
    }

    func point(at place: Int) {
        guard look.on != UInt32(place) else { return }
        core.light(at: UInt32(place))
        catchUp()
    }

    /// Closes the dialog and sends the prompt that is lit.
    func send() {
        guard !look.rows.isEmpty else { return }
        close()
        composer.act { _ = $0.sendPrompt(picker: core) }
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        closed()
    }
}

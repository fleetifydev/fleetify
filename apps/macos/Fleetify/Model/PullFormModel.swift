import FleetifyCore
import Observation

/// The dialog in which the user writes a pull request (`git/pr-dialog.tsx`).
/// Making it goes on without the dialog.
@MainActor
@Observable
final class PullFormModel: PageForm {
    enum Part { case title, text }

    enum Stands: Equatable {
        case written, making
        case failed(String)
        case made(number: UInt64, url: String)
    }

    var title: String
    var text = ""
    var isDraft: Bool
    private(set) var stands = Stands.written
    /// What the agent writes now, and why it didn't.
    private(set) var writing: Part?
    private(set) var wrote: Set<Part> = []
    private(set) var unwritten: (part: Part, why: String)?
    let head: String
    let base: String
    /// What happens to the folder.
    let commits: String?

    @ObservationIgnored private let core: PullForm
    /// Tells the user what didn't work once it is closed.
    @ObservationIgnored private let tell: (String, String) -> Void
    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private var isOpen = true

    init(
        core: PullForm, isDraft: Bool, tell: @escaping (String, String) -> Void, closed: @escaping () -> Void
    ) {
        (self.core, self.isDraft, self.tell, self.closed) = (core, isDraft, tell, closed)
        (title, head, base, commits) = (core.title(), core.head(), core.base(), core.commits())
    }

    /// The text, for a field that can be closed.
    var openText: String? {
        get { text }
        set { text = newValue ?? "" }
    }

    /// GitHub takes no more letters.
    static let most = 65000

    /// How much of the description is too long.
    var tooMuch: Int { max(0, text.count - Self.most) }

    var canMake: Bool {
        guard writing == nil, !title.allSatisfy(\.isWhitespace) else { return false }
        return switch stands {
        case .written, .failed: true
        case .making, .made: false
        }
    }

    func make() {
        guard canMake else { return }
        stands = .making
        let cut = "\n\n[…body truncated]"
        let text = tooMuch > 0 ? String(text.prefix(Self.most - cut.count)) + cut : text
        Task {
            let made = await core.make(title: title, body: text, isDraft: isDraft)
            switch made {
            case .made(let number, let url): stands = .made(number: number, url: url)
            case .not(let why):
                guard isOpen else { return tell("No pull request was made", why) }
                stands = .failed(why)
            }
        }
    }

    /// Has the agent write one of the two.
    func write(_ part: Part) {
        guard writing == nil, stands != .making else { return }
        (writing, unwritten) = (part, nil)
        Task {
            switch await core.write() {
            case .written(let title, let body):
                if part == .title { self.title = title } else { text = body }
                wrote.insert(part)
            case .not(let why): unwritten = (part, why)
            }
            writing = nil
        }
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        closed()
    }

    /// A press beside it must not throw away what was written.
    func pressedBeside() {
        switch stands {
        case .made: close()
        case .written where title == core.title() && text.isEmpty: close()
        default: break
        }
    }
}

extension AppModel {
    /// Opens the dialog in which the user writes a pull request for the session
    /// of the composer.
    func writePull(isDraft: Bool) {
        guard !isUnderForm, let form = composer?.act({ $0.pullForm() }) else { return }
        composer?.givesKeyboardAway()
        open(form, isDraft: isDraft)
    }
}

import FleetifyCore
import Observation

/// What an agent says of what a session's branch changes
/// (`git/review-dialog.tsx`).
@MainActor
@Observable
final class ReviewModel: PageForm {
    enum Stands: Equatable {
        case reading
        case written(String)
        case failed(String)
    }

    private(set) var stands = Stands.reading
    /// The agent, as far as it is known who.
    private(set) var by: String?
    let base: String
    /// Who is asked.
    let asked: String

    @ObservationIgnored let texts = PageTexts()
    @ObservationIgnored let page = PageScroll(startsAtEnd: false)
    @ObservationIgnored private let core: ReviewForm
    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private var isOpen = true

    init(core: ReviewForm, asked: String, closed: @escaping () -> Void) {
        (self.core, self.asked, self.closed) = (core, asked, closed)
        base = core.base()
        texts.scroll = { [weak self] in self?.page.move(by: $0) }
        read()
    }

    func again() {
        guard stands != .reading else { return }
        stands = .reading
        texts.clear()
        read()
    }

    private func read() {
        Task {
            switch await core.review() {
            case .written(let text, let by): (stands, self.by) = (.written(text), by.isEmpty ? nil : by)
            case .not(let why): stands = .failed(why)
            }
        }
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        closed()
    }
}

extension AppModel {
    /// Has an agent review the changes of the session of the composer.
    func reviewChanges(by agent: String) {
        guard !isUnderForm, let form = composer?.act({ $0.reviewForm() }) else { return }
        composer?.givesKeyboardAway()
        open(form, by: agent)
    }
}

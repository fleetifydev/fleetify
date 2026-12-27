import AppKit
import FleetifyCore
import Observation

/// The dialog that sends feedback (`feedback-modal.tsx`). What it sends goes on
/// without it.
@MainActor
@Observable
final class FeedbackModel: PageForm {
    struct Picture: Identifiable {
        let id = UUID()
        let sent: FeedbackPicture
        /// What shows of it. Nothing of a drawing (SVG), which may name files.
        let shown: NSImage?
    }

    enum Stands: Equatable {
        case written, sending, sent
        case failed(String)
    }

    static let subjects = feedbackSubjects()
    static let most = Int(feedbackMostPictures())

    var about = FeedbackAbout.other
    var text = ""
    var email: String
    private(set) var pictures: [Picture] = []
    private(set) var stands = Stands.written

    @ObservationIgnored private let core: Core
    /// Tells the user what didn't work once it is closed.
    @ObservationIgnored private let tell: (String, String) -> Void
    @ObservationIgnored private let closed: () -> Void
    @ObservationIgnored private var isOpen = true
    /// The system's window is open.
    @ObservationIgnored private var isPicking = false

    init(core: Core, tell: @escaping (String, String) -> Void, closed: @escaping () -> Void) {
        self.core = core
        self.tell = tell
        self.closed = closed
        email = core.accountDetails().email ?? ""
    }

    /// The text, for a field that can be closed.
    var openText: String? {
        get { text }
        set { text = newValue ?? "" }
    }

    /// What is asked while nothing is written.
    var asks: String { Self.subjects.first { $0.about == about }?.asks ?? "" }

    /// What it says went wrong.
    var trouble: String? { if case .failed(let why) = stands { why } else { nil } }

    /// It can be written in, and isn't on its way.
    private var isStill: Bool { stands != .sending && stands != .sent }

    var canSend: Bool { isStill && !trimmed(text).isEmpty }

    func send() {
        guard canSend else { return }
        stands = .sending
        Task {
            let why = await core.sendFeedback(
                about: about, text: text, email: email, pictures: pictures.map(\.sent)
            )
            guard isOpen else {
                if let why { tell("Couldn't send your feedback", why) }
                return
            }
            guard why == nil else { return stands = .failed(why ?? "") }
            stands = .sent
            // The thanks show for a while.
            try? await Task.sleep(for: .milliseconds(1600))
            close()
        }
    }

    // MARK: Its pictures

    var hasRoom: Bool { pictures.count < Self.most }

    func askForPictures() {
        guard !isPicking, hasRoom else { return }
        isPicking = true
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.begin { [weak self] answer in
            self?.isPicking = false
            if answer == .OK { self?.attach(panel.urls) }
        }
    }

    private func attach(_ files: [URL]) {
        Task {
            var isWhole = true
            for file in files where hasRoom {
                let picture = await core.feedbackPicture(path: file.path(percentEncoded: false))
                guard let picture else {
                    isWhole = false
                    continue
                }
                // There may be no room any more by now.
                guard hasRoom else { break }
                let isDrawing = picture.kind == "image/svg+xml"
                pictures.append(Picture(sent: picture, shown: isDrawing ? nil : readPluginPicture(picture.data)))
            }
            if isStill { stands = isWhole ? .written : .failed("Only pictures of up to 5 MB can go with it.") }
        }
    }

    func remove(_ picture: Picture) { pictures.removeAll { $0.id == picture.id } }

    // MARK: Its end

    func close() {
        guard isOpen else { return }
        isOpen = false
        closed()
    }

    /// A press beside it must not throw away what was written.
    func pressedBeside() {
        if stands == .sent || trimmed(text).isEmpty && pictures.isEmpty { close() }
    }
}

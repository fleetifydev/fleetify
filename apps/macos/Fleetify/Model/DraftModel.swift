import AppKit
import FleetifyCore
import Observation
import UniformTypeIdentifiers

/// A session that isn't started yet, as a window shows it: a copy of the
/// core's, and what is typed in the menus of the row over its composer.
@MainActor
@Observable
final class DraftModel {
    @ObservationIgnored let core: SessionDraft

    private(set) var state: DraftState
    /// Counts what the core told, for its lists: they are asked for as they show.
    private(set) var changes = 0

    /// The address of a repository to clone, and why it can't be.
    var address = "" { didSet { refused = nil } }
    private(set) var refused: String?
    /// What the repositories and the conversations are searched for.
    var filter = ""
    var search = ""

    /// The image and the service of the compose file for a container.
    var image = "" { didSet { typed() } }
    var service = "" { didSet { typed() } }

    @ObservationIgnored weak var composer: ComposerModel?
    /// Does what follows once its start came to an end.
    @ObservationIgnored var ended: (DraftStart) -> Void = { _ in }
    /// Does what follows once something was picked for a session that is there
    /// already.
    @ObservationIgnored var picked: (DraftPicked) -> Void = { _ in }
    /// The window shows it. One that is being started is followed without that.
    @ObservationIgnored private var isShown = true
    @ObservationIgnored private var updates: DraftUpdates?

    init(core: SessionDraft) {
        self.core = core
        state = core.look()
    }

    // MARK: What the core tells

    /// Follows the draft until the window left it, and its start is done.
    func follow() async {
        let updates = core.subscribe()
        self.updates = updates
        look()
        while !isDone, await updates.next() { look() }
        updates.close()
    }

    private var isDone: Bool { !isShown && state.start != .underway }

    /// The window shows something else from now on.
    func leave() {
        isShown = false
        // Its start may be so new that the core hasn't told of it yet.
        look()
        // This ends the wait for more.
        if isDone { updates?.close() }
    }

    private func look() {
        changes += 1
        let (before, now) = (state, core.look())
        if now != before { state = now }
        if let what = now.picked, before.picked == nil { picked(what) }
        guard now.start != before.start else { return }
        switch now.start {
        case .started, .failed: ended(now.start)
        case .no, .underway: break
        }
    }

    /// Puts the message that it couldn't be started with back into the field.
    /// The start is looked at anew: the next one may fail for the same reason.
    func takeBack() {
        composer?.act { $0.takeBack() }
        look()
    }

    /// Has the core do something, which shows at once.
    func act(_ action: (SessionDraft) -> Void) {
        action(core)
        look()
    }

    // MARK: Where it works

    /// Asks the user for a folder to work in.
    func askForFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.begin { [weak self] answer in
            guard answer == .OK, let folder = panel.urls.first else { return }
            self?.work(in: folder.folderPath)
        }
    }

    /// Asks for the folder that a container is to have. The menu stays open.
    func askForMount() {
        ask(for: nil) { [weak self] path in self?.act { $0.mountFolder(path: path) } }
    }

    /// Asks for the Dockerfile, or for the compose file.
    func askForContainerFile(isCompose: Bool) {
        ask(for: isCompose ? [.yaml] : []) { [weak self] path in self?.act { $0.pickContainerFile(path: path) } }
    }

    /// Asks for a file of these types, of any without them, or for a folder.
    private func ask(for types: [UTType]?, then take: @escaping @MainActor (String) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseFiles = types != nil
        panel.canChooseDirectories = types == nil
        if let types, !types.isEmpty { panel.allowedContentTypes = types }
        panel.begin { answer in
            guard answer == .OK, let picked = panel.urls.first else { return }
            take(picked.folderPath)
        }
    }

    private func typed() {
        act { $0.typeContainer(image: image, service: service) }
    }

    /// Has a compose file written that has the image and a container for the
    /// agent.
    func writeComposeFile() {
        Task {
            if let service = await core.writeComposeFile() { self.service = service }
            look()
        }
    }

    func work(in folder: String) {
        close(.source)
        act { $0.pickFolder(path: folder) }
    }

    func clone(_ repository: Repository) {
        close(.source)
        act { $0.pickRepository(url: repository.url) }
    }

    /// Whether there is an address to use.
    var hasAddress: Bool {
        !state.isChecking && !address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Clones what is at the address that was typed, if it can be read.
    func useAddress() {
        guard hasAddress else { return }
        refused = nil
        Task {
            let check = await core.useAddress(typed: address)
            look()
            switch check {
            case .used:
                address = ""
                close(.source)
            case .refused(let why): refused = why
            case .dropped: break
            }
        }
    }

    /// Has it start on a branch. `tell` says why that can't be, if it can't.
    func pick(_ branch: BranchRow, remote: Bool, tell: @escaping @MainActor (DraftNotice) -> Void) {
        Task {
            let notice = await core.pickBranch(branch: branch.name, remote: remote)
            look()
            close(.branches)
            if let notice { tell(notice) }
        }
    }

    /// Has it go on with a conversation.
    func resume(_ conversation: ConversationRow) {
        close(.history)
        if !conversation.isOn { act { $0.resume(conversation: conversation.id) } }
    }

    // MARK: Its menus

    func turn(_ menu: ComposerModel.Open) {
        guard let composer else { return }
        composer.turn(menu)
        if composer.open == menu { read(menu) }
    }

    func show(_ menu: ComposerModel.Open) {
        composer?.show(menu)
        read(menu)
    }

    /// Has the core read what the menu shows.
    private func read(_ menu: ComposerModel.Open) {
        switch menu {
        case .source: act { $0.lookAt(tab: $0.look().tab) }
        case .branches: act { $0.lookAtBranches() }
        default: break
        }
    }

    /// Closes the menu, if it is still open.
    private func close(_ menu: ComposerModel.Open) {
        if composer?.open == menu { composer?.close() }
    }
}

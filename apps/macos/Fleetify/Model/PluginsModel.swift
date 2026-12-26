import FleetifyCore
import Observation

/// What the page of the plugins shows.
enum PluginsView: String {
    case discover = "Discover"
    case installed = "Installed"
    case sources = "Sources"

    var about: String {
        switch self {
        case .discover: "Plugins, skills, MCPs and hooks for your agents."
        case .installed: "What's currently active across your agents."
        case .sources: "Plugin catalogs Fleet pulls plugins from."
        }
    }
}

/// The page of the plugins (`marketplace/`), while the user is on it.
@MainActor
@Observable
final class PluginsModel {
    private(set) var look: PluginsLook
    private(set) var catalog: PluginCatalog
    private(set) var view = PluginsView.discover
    /// What plugins are looked for by.
    var query = "" {
        didSet { if query != oldValue { find() } }
    }
    /// The kinds that narrow the list.
    private(set) var kinds: [PluginKind] = [] { didSet { find() } }
    /// The dialog that the user opened over the page.
    private(set) var form: PluginForm?
    /// How often the keyboard was asked for in the field to look for plugins.
    private(set) var searches = 0
    /// The page of one plugin, which is open over the view.
    private(set) var page: PluginPageModel?

    @ObservationIgnored private let app: Core
    @ObservationIgnored let core: PluginBrowser
    /// It was followed until the window closed.
    @ObservationIgnored private var isOver = false
    /// Tells the user what didn't work, and why, wherever they are.
    @ObservationIgnored let tell: (String, String) -> Void

    init(core: Core, tell: @escaping (String, String) -> Void) {
        app = core
        self.core = core.pluginBrowser()
        self.tell = tell
        look = self.core.look()
        catalog = self.core.catalog(query: "", kinds: [])
    }

    /// Goes on until the task that calls this is cancelled, as when the window
    /// closes. It can be called again.
    func follow() async {
        if isOver { core.read() }
        isOver = true
        let updates = core.updates()
        await withTaskCancellationHandler {
            repeat { catchUp() } while await updates.next()
        } onCancel: {
            // Rust doesn't hear of the cancellation: this ends the wait.
            updates.close()
        }
    }

    private func catchUp() {
        let next = core.look()
        if next != look { look = next }
        find()
        page?.catchUp()
        lookAtServers()
    }

    /// Has the servers looked at that nobody has looked at yet, where the rows
    /// have a button to connect them.
    private func lookAtServers() {
        if view == .installed, page == nil { core.lookAtServers() }
    }

    private func find() {
        let next = core.catalog(query: query, kinds: kinds)
        if next != catalog { catalog = next }
    }

    /// The user goes to another page: nobody sees any more what didn't work. What
    /// a dialog began goes on, and tells them over the window.
    func left() {
        form = nil
        leavePage()
        core.forgetFailures()
    }

    // MARK: Where the user is on it

    /// Goes to a view, or from the one that shows back to what there is to
    /// discover.
    func show(_ next: PluginsView) {
        view = view == next ? .discover : next
        core.forgetFailures()
        if view == .installed { core.readBackups() }
        catchUp()
    }

    /// Opens the page of a plugin.
    func open(_ address: PluginAddress) {
        leavePage()
        core.forgetFailures()
        page = PluginPageModel(core: core.page(address: address), app: app, tell: tell)
    }

    /// Goes back from it to the view.
    func goBack() {
        leavePage()
        core.forgetFailures()
        catchUp()
    }

    private func leavePage() {
        page?.left()
        page = nil
    }

    /// Goes to the field to look for plugins. False where there is none.
    func search() -> Bool {
        guard view == .discover, page == nil, !look.sources.isEmpty, form == nil else { return false }
        searches += 1
        return true
    }

    func turn(_ kind: PluginKind) {
        if kinds.contains(kind) { kinds.removeAll { $0 == kind } } else { kinds.append(kind) }
    }

    func clearKinds() { kinds = [] }

    /// An update that brings more than it says, where updates show and no other
    /// dialog is open. Several show one after another.
    var review: PluginUpdateReview? { (view == .installed || page != nil) && form == nil ? look.review : nil }

    // MARK: What is done

    /// Asks whether to install a plugin.
    func offer(_ address: PluginAddress) {
        if let offer = core.offer(address: address) { form = PluginInstallForm(offer: offer, page: self) }
    }

    /// The same of the one whose page is open.
    func offerPage() {
        if let offer = page?.core.offer() { form = PluginInstallForm(offer: offer, page: self) }
    }

    func askToUninstall(_ id: String, _ title: String) {
        form = PluginUninstallForm(id: id, title: title, page: self)
    }

    func addSource() { form = PluginSourceForm(page: self) }

    fileprivate func close(_ form: PluginForm) {
        if self.form === form { self.form = nil }
    }

    func update(_ id: String) { core.update(id: id) }

    func updateAll() { core.updateAll() }

    func agree(to review: PluginUpdateReview) {
        if !review.isUpdating { core.agree(id: review.id) }
    }

    /// Not while it goes on: how that ends is to be seen.
    func refuse(_ review: PluginUpdateReview) {
        if !review.isUpdating { core.refuse(id: review.id) }
    }

    func turn(_ row: PluginRow) {
        guard !row.isSwitching else { return }
        run("Couldn't \(row.isOn ? "disable" : "enable") \(row.title)") { await $0.turn(id: row.id, on: !row.isOn) }
    }

    func dismiss(_ notice: PluginBackupRow) { core.dismissNotice(plugin: notice.plugin) }

    func turn(_ source: PluginSourceRow) {
        run("Couldn't \(source.isOn ? "disable" : "enable") “\(source.name)”") {
            await $0.turnSource(id: source.id, on: !source.isOn)
        }
    }

    func refresh(_ source: PluginSourceRow) {
        guard !source.isRefreshing else { return }
        run("Couldn't refresh “\(source.name)”") { await $0.refreshSource(id: source.id) }
    }

    func remove(_ source: PluginSourceRow) {
        run("Couldn't remove “\(source.name)”") { await $0.removeSource(id: source.id) }
    }

    // MARK: The sign-ins of their servers

    /// Has the user sign in to a server in the browser. What fails shows beside
    /// it.
    func connect(_ server: String) {
        Task { [weak self, core] in
            // Nobody waits for it any more once the page is gone.
            guard let page = await core.signIn(server: server), self != nil else { return }
            core.opened(server: server, isOpen: openPage(page))
        }
    }

    /// Tells the user if it fails, also once the page is gone.
    private func run(_ fails: String, _ call: @escaping (PluginBrowser) async -> String?) {
        Task { [core, tell] in
            if let why = await call(core) { tell(fails, why) }
        }
    }
}

// MARK: Its dialogs

/// A dialog over the page, which stays open until what it does is over.
@MainActor
@Observable
class PluginForm: PageForm {
    private(set) var isBusy = false
    private(set) var error: String?
    @ObservationIgnored fileprivate weak var page: PluginsModel?
    @ObservationIgnored fileprivate let core: PluginBrowser
    @ObservationIgnored private let tell: (String, String) -> Void

    fileprivate init(page: PluginsModel) {
        self.page = page
        core = page.core
        tell = page.tell
    }

    /// Something is written in it, which a press beside it must not throw away.
    var isFilled: Bool { false }

    /// What came of what it did.
    enum Outcome {
        case done
        /// It goes on. Without the dialog the user is told this instead.
        case more(String)
        case failed(String)
    }

    /// Does what it is there for. If the dialog has gone with its page by then,
    /// the user is told over the window of what `fails`.
    fileprivate func begin(_ fails: String, _ call: @escaping () async -> Outcome) {
        guard !isBusy else { return }
        isBusy = true
        error = nil
        Task {
            let outcome = await call()
            isBusy = false
            let isThere = page?.form === self
            switch outcome {
            case .done: page?.close(self)
            case .more(let left): if !isThere { tell(fails, left) }
            case .failed(let why): if isThere { error = why } else { tell(fails, why) }
            }
        }
    }

    func close() {
        if !isBusy { page?.close(self) }
    }

    func pressedBeside() {
        if !isFilled { close() }
    }
}

/// Installing a plugin (`InstallDialog.tsx`).
final class PluginInstallForm: PluginForm {
    let look: PluginOfferLook
    /// What is typed for its secrets, by their keys.
    private var secrets: [String: String] = [:]
    subscript(secret key: String) -> String {
        get { secrets[key] ?? "" }
        set { secrets[key] = newValue }
    }
    /// What is really in it, once the backend found more than it says: the next
    /// press agrees to that.
    private(set) var found: PluginFound?
    @ObservationIgnored private let offer: PluginOffer

    fileprivate init(offer: PluginOffer, page: PluginsModel) {
        self.offer = offer
        look = offer.look()
        super.init(page: page)
    }

    override var isFilled: Bool { secrets.values.contains { !$0.isEmpty } }

    func install() {
        begin("Couldn't install \(look.title)") { [self] in
            switch await offer.install(secrets: secrets) {
            case .done: return .done
            case .exceeds(let found):
                self.found = found
                return .more("It ships more than its listing shows. Install it again to look.")
            case .failed(let why): return .failed(why)
            }
        }
    }
}

/// Taking one away (`UninstallDialog.tsx`).
final class PluginUninstallForm: PluginForm {
    let title: String
    @ObservationIgnored private let id: String

    fileprivate init(id: String, title: String, page: PluginsModel) {
        self.title = title
        self.id = id
        super.init(page: page)
    }

    func uninstall() {
        begin("Couldn't uninstall \(title)") { [self] in
            await core.uninstall(id: id).map { .failed($0) } ?? .done
        }
    }
}

/// Adding a source (`AddSourceDialog.tsx`).
final class PluginSourceForm: PluginForm {
    var repository = ""
    var name = ""

    var isReady: Bool { !isBlank(repository) }
    override var isFilled: Bool { !isBlank(repository) || !isBlank(name) }

    private func isBlank(_ text: String) -> Bool { text.allSatisfy(\.isWhitespace) }

    func add() {
        guard isReady else { return }
        begin("Couldn't add \(pluginSourceName(name: name, repository: repository))") { [self] in
            await core.addSource(repository: repository, name: name).map { .failed($0) } ?? .done
        }
    }
}

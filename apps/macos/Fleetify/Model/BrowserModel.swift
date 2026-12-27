import AppKit
import FleetifyCore
import Observation
import WebKit

/// The browser beside the chats: one page for all sessions, for as long as its
/// view is open (`workspace/views/browser-view.tsx`).
///
/// A page gets nothing of the app's. Where it goes is asked of the core, and so
/// is what its picker says, which only counts while the user picks
/// (docs/native/adr/0008-webview-strategy.md).
@MainActor
@Observable
final class BrowserModel: NSObject {
    private(set) var settings: BrowserSettings
    /// Where the page is, or what is typed over that.
    private(set) var address = ""
    /// The keyboard is in the address field.
    var isWriting = false { didSet { if isWriting != oldValue { (isTyping, suggested) = (false, []) } } }
    private(set) var isTyping = false
    /// Visited pages that fit what is typed.
    private(set) var suggested: [PageVisit] = []
    private(set) var page: WKWebView?
    /// What the page is called, and its icon.
    private(set) var title: String?
    private(set) var icon: NSImage?
    /// Why a page doesn't open.
    private(set) var trouble: String?
    /// What is said for a moment.
    private(set) var notice: Notice?
    /// The user picks an element of the page.
    private(set) var isPicking = false
    /// The page as it is marked up, in place of the page.
    private(set) var marked: MarkedPage?
    private(set) var tool = PageMarkTool.pen
    /// The page has a picker that began.
    @ObservationIgnored private var picks = false
    /// Takes what was picked, and what the user wrote about it.
    @ObservationIgnored var picked: @MainActor (PageElement, String) -> Void = { _, _ in }
    /// The dev servers of the session beside.
    private(set) var servers: [DevServer] = []

    struct Notice: Equatable {
        let text: String
        /// The file that it is about.
        var path: String?
    }

    /// As Safari says who it is: sites serve WebKit alone an older page.
    private static let agent = """
        Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) \
        Version/17.6 Safari/605.1.15
        """
    /// What the pages keep on this Mac is apart from the rest of the app's.
    private static let store = UUID(uuid: (
        0x66, 0x6c, 0x65, 0x65, 0x74, 0x62, 0x72, 0x6f, 0x77, 0x73, 0x65, 0x72, 0x30, 0x30, 0x30, 0x31
    ))
    private nonisolated static let largestIcon = 1_000_000

    @ObservationIgnored let core: BrowserBook
    @ObservationIgnored private let agents: AgentsFollowed
    @ObservationIgnored private var watches: [NSKeyValueObservation] = []
    /// Where an agent waits for the page to come to.
    @ObservationIgnored private var awaited: PageOpened?
    @ObservationIgnored private var iconOf: String?
    /// The address that couldn't be loaded, which isn't the page's own.
    @ObservationIgnored private var failedAt: String?

    init(core: Core) {
        self.core = core.browser()
        settings = self.core.settings()
        let path = self.core.followAgents()
        agents = AgentsFollowed(path: path)
        super.init()
        Task { [weak self] in
            // The page that an agent opened where nobody sees it.
            while let address = await path.next() {
                guard let self else { return }
                if address != self.address { self.load(address) }
            }
        }
    }

    /// The view is closed, and the page with it.
    func close() {
        agents.path.close()
        core.close()
        awaited = nil
        (isPicking, marked) = (false, nil)
        watches = []
        page?.stopLoading()
        page?.removeFromSuperview()
        page = nil
    }

    // MARK: Where it goes

    /// Opens what was typed: an address, or what is searched for.
    func go(_ typed: String) {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty else { return }
        if marked != nil { endMarking() }
        load(pageTarget(typed: typed))
    }

    private func load(_ target: String) {
        (isTyping, suggested) = (false, [])
        failedAt = nil
        address = target
        trouble = pageRefusal(address: target)
        guard trouble == nil, let url = URL(string: target) else { return }
        (page ?? start()).load(URLRequest(url: url))
    }

    func back() { page?.goBack() }

    func forward() { page?.goForward() }

    func reload() {
        if let failedAt { load(failedAt) } else if let page { page.reload() } else { go(address) }
    }

    /// Reads all of it anew.
    func reloadWhole() { page?.reloadFromOrigin() }

    private func start() -> WKWebView {
        let how = WKWebViewConfiguration()
        how.websiteDataStore = WKWebsiteDataStore(forIdentifier: Self.store)
        // In the page's own world: only there can it be seen what draws an element.
        let picker = WKUserScript(source: pagePicker(), injectionTime: .atDocumentStart, forMainFrameOnly: true)
        how.userContentController.addUserScript(picker)
        let page = WKWebView(frame: .zero, configuration: how)
        page.customUserAgent = Self.agent
        page.isInspectable = true
        page.navigationDelegate = self
        page.uiDelegate = self
        watches = [
            page.observe(\.url) { [weak self] _, _ in
                MainActor.assumeIsolated { self?.moved() }
            },
            page.observe(\.title) { [weak self] _, _ in
                MainActor.assumeIsolated { self?.named() }
            },
        ]
        self.page = page
        core.show(page: SharedPage { [weak self] in self?.answer($0) })
        return page
    }

    /// The page is at another address, or on its way to one.
    private func moved() {
        guard let page, let now = page.url?.absoluteString else { return }
        if !isTyping { address = now }
        // A page can move without being loaded again.
        if !page.isLoading, title != nil {
            core.visit(address: now)
            named()
        }
    }

    /// It is there.
    private func arrived() {
        guard let now = page?.url?.absoluteString, now != "about:blank" else { return }
        core.visit(address: now)
        let host = pageHost(address: now)
        title = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        icon = nil
        named()
    }

    private func named() {
        guard let page, !page.isLoading || title != nil, let name = page.title, !name.isEmpty,
            let now = page.url?.absoluteString
        else { return }
        title = name
        core.name(address: now, title: name)
    }

    // MARK: What the user types

    /// The address, as the field has it. What it gets here, the user typed.
    var written: String {
        get { address }
        set { if newValue != address { type(newValue) } }
    }

    private func type(_ typed: String) {
        address = typed
        isTyping = true
        suggested = address.trimmingCharacters(in: .whitespaces).isEmpty ? [] : core.suggest(typed: address)
    }

    // MARK: What is kept

    var isMarked: Bool { settings.bookmarks.contains(address) }

    func turnBookmark() {
        guard !address.isEmpty else { return }
        core.turnBookmark(address: address)
        settings = core.settings()
    }

    func turnBar() { keep(hasBar: !settings.hasBar, settings.viewport) }

    func show(as viewport: PageViewport) { keep(hasBar: settings.hasBar, viewport) }

    private func keep(hasBar: Bool, _ viewport: PageViewport) {
        keep(BrowserSettings(bookmarks: settings.bookmarks, hasBar: hasBar, viewport: viewport, picks: settings.picks))
    }

    private func keep(_ changed: BrowserSettings) {
        settings = changed
        core.setSettings(settings: changed)
    }

    func findServers(of session: String) {
        let found = core.servers(sessionId: session)
        if found != servers { servers = found }
    }

    /// Opens the server that the user says the session has.
    func addServer(_ typed: String, to session: String) {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !typed.isEmpty else { return }
        core.addServer(sessionId: session, address: pageTarget(typed: typed))
        findServers(of: session)
        go(typed)
    }

    /// Forgets what the pages kept on this Mac: their cookies and their files.
    func clearData() {
        let kinds = WKWebsiteDataStore.allWebsiteDataTypes()
        page?.configuration.websiteDataStore.removeData(ofTypes: kinds, modifiedSince: .distantPast) {}
    }

    // MARK: What is done with the page

    /// WebKit's own tools for whoever writes the page. It has no other way to
    /// open them than the one its menu takes.
    func inspect() {
        let (tools, show) = (NSSelectorFromString("_inspector"), NSSelectorFromString("show"))
        guard let page, page.responds(to: tools),
            let inspector = page.perform(tools)?.takeUnretainedValue() as? NSObject, inspector.responds(to: show)
        else { return }
        inspector.perform(show)
    }

    func savePicture() {
        page?.takeSnapshot(with: nil) { [weak self] picture, _ in
            self?.save(picture.flatMap { MarkedPage(picture: $0).png() })
        }
    }

    private func save(_ png: Data?) {
        guard let png else { return say(Notice(text: "Couldn't save the screenshot")) }
        Task { [weak self, core] in
            switch await core.savePicture(png: png) {
            case .at(let path): self?.say(Notice(text: "Screenshot saved to Downloads", path: path))
            case .failed(let why): self?.say(Notice(text: "Couldn't save the screenshot: \(why)"))
            }
        }
    }

    // MARK: Picking an element

    /// Begins or ends it. Of a page that is marked up, that throws the marks away.
    func turnPicking() {
        if marked != nil { endMarking() } else if page != nil { pick(!isPicking) }
    }

    /// Has the page pick, as it does already or did before it was marked up.
    func pickAgain() {
        endMarking()
        pick(true)
    }

    func pick(by mode: PickMode) {
        keep(BrowserSettings(
            bookmarks: settings.bookmarks, hasBar: settings.hasBar, viewport: settings.viewport, picks: mode))
        if isPicking, marked == nil { pick(true) }
    }

    private func pick(_ isOn: Bool) {
        isPicking = isOn
        run(isOn ? settings.picks : nil)
    }

    /// Has the picker in the page begin, or end without a mode.
    private func run(_ mode: PickMode?, then: @escaping @MainActor () -> Void = {}) {
        page?.evaluateJavaScript(pagePicks(mode: mode)) { [weak self] began, _ in
            self?.picks = mode != nil && began as? Bool == true
            then()
        }
    }

    private func hear(_ said: PagePick) {
        switch said {
        case .copy(let text):
            // A page can say that too, and has no say over the clipboard else.
            if settings.picks != .ask { copyToPasteboard(text) }
        case .dismissed: isPicking = false
        case .element(let element, let words):
            isPicking = false
            picked(element, words)
        }
    }

    // MARK: Marking it up

    /// Takes a picture of the page to draw on, or goes on with another tool.
    func mark(with tool: PageMarkTool) {
        self.tool = tool
        guard marked == nil, let page else { return }
        // What the picker shows isn't the page's. The keys aren't for a page that
        // can't be seen.
        run(nil) { [weak self, weak page] in
            page?.takeSnapshot(with: nil) { [weak self, weak page] picture, error in
                // The user may have stopped meanwhile.
                guard let self, let page, self.page === page, isPicking, marked == nil else { return }
                guard let picture else {
                    let why = error.map { ": \($0.localizedDescription)" } ?? ""
                    say(Notice(text: "Couldn't capture the page\(why)"))
                    return pick(true)
                }
                if page.holdsKeyboard { page.window?.makeFirstResponder(nil) }
                marked = MarkedPage(picture: picture)
            }
        }
    }

    func add(_ mark: PageMark) { marked?.marks.append(mark) }

    /// The words that are being written on it.
    var words: String {
        get { marked?.writing?.words ?? "" }
        set { marked?.writing?.words = newValue }
    }

    func write(at place: CGPoint) {
        marked?.keepWords()
        marked?.writing = MarkedPage.Writing(at: place)
    }

    func keepWords() { marked?.keepWords() }

    /// Escape in a field of the view.
    func leaveField(in window: NSWindow?) {
        if marked?.writing != nil, !isWriting { marked?.writing = nil } else { window?.makeFirstResponder(nil) }
    }

    func undoMark() { _ = marked?.marks.popLast() }

    func saveMarked() {
        keepWords()
        save(marked?.png())
    }

    func endMarking() { (marked, isPicking) = (nil, false) }

    private func say(_ said: Notice) {
        notice = said
        Task { [weak self] in
            guard await rest(5), let self, notice == said else { return }
            notice = nil
        }
    }

    // MARK: What the agents ask

    private func answer(_ asked: SharedPage.Asked) {
        guard let page else { return }
        switch asked {
        case .read(let answer):
            let text = "document.body ? (document.body.innerText || '').slice(0, 30000) : ''"
            page.evaluateJavaScript(text, in: nil, in: .defaultClient) { [weak page] read in
                guard let page, case .success(let text) = read, let text = text as? String else { return }
                answer.give(address: page.url?.absoluteString ?? "", title: page.title ?? "", text: text)
            }
        case .go(let address, let answer):
            awaited = answer
            load(address)
        }
    }

    /// The page is there, or won't be.
    private func ended() {
        let answer = awaited
        awaited = nil
        answer?.give(address: page?.url?.absoluteString ?? address, title: page?.title ?? "")
    }

    // MARK: Its icon

    private func findIcon() {
        guard let page, let now = page.url?.absoluteString else { return }
        iconOf = now
        let find = """
            (function () {
              var link = document.querySelector('link[rel~="icon"], link[rel="apple-touch-icon"]');
              return (link && link.href) || location.origin + '/favicon.ico';
            })()
            """
        page.evaluateJavaScript(find, in: nil, in: .defaultClient) { [weak self] found in
            guard case .success(let found) = found, let place = found as? String else { return }
            Task { [weak self] in
                guard let bytes = await Self.icon(at: place), let picture = NSImage(data: bytes) else { return }
                guard let self, iconOf == now, self.page?.url?.absoluteString == now else { return }
                icon = picture
            }
        }
    }

    /// The page says where its icon is, so that is asked for as little as a page
    /// is, and without what the user is signed in with.
    private nonisolated static func icon(at place: String) async -> Data? {
        guard place.utf8.count <= largestIcon, let url = URL(string: place) else { return nil }
        if url.scheme == "data" { return try? Data(contentsOf: url) }
        guard pageRefusal(address: place) == nil else { return nil }
        var asks = URLRequest(url: url, timeoutInterval: 10)
        asks.httpShouldHandleCookies = false
        guard let (answer, _) = try? await URLSession.shared.bytes(for: asks) else { return nil }
        // Whoever sends it can go on without end.
        var icon = Data()
        do {
            for try await byte in answer {
                guard icon.count < largestIcon else { return nil }
                icon.append(byte)
            }
        } catch { return nil }
        return icon
    }
}

extension BrowserModel: WKNavigationDelegate, WKUIDelegate {
    func webView(_: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let address = action.request.url?.absoluteString else { return .cancel }
        switch pageStep(address: address, isPicking: isPicking) {
        case .load: return .allow
        case .stay: return .cancel
        case .says(let pick):
            // What a frame in it says isn't its picker's.
            if action.sourceFrame.isMainFrame { hear(pick) }
            return .cancel
        }
    }

    func webView(_: WKWebView, didCommit _: WKNavigation!) {
        (trouble, failedAt) = (nil, nil)
        arrived()
        // The picker of another page doesn't pick yet. It may not be there either.
        picks = false
        if isPicking, marked == nil { pick(true) }
    }

    func webView(_: WKWebView, didFinish _: WKNavigation!) {
        named()
        findIcon()
        ended()
        // Once more would close what the user writes to the picker.
        if isPicking, marked == nil, !picks { pick(true) }
    }

    func webView(_: WKWebView, didFail _: WKNavigation!, withError error: any Error) { failed(error) }

    func webView(_: WKWebView, didFailProvisionalNavigation _: WKNavigation!, withError error: any Error) {
        failed(error)
    }

    private func failed(_ error: any Error) {
        let error = error as NSError
        // Another page came first, or the page itself was refused.
        let isOver = error.domain == NSURLErrorDomain && error.code == NSURLErrorCancelled
        let isRefused = error.domain == "WebKitErrorDomain" && error.code == 102
        guard !isOver, !isRefused else { return }
        failedAt = (error.userInfo[NSURLErrorFailingURLErrorKey] as? URL)?.absoluteString
        if let failedAt, !isTyping { address = failedAt }
        trouble = error.localizedDescription
        ended()
    }

    /// It isn't loaded again by itself: it could end the same way each time.
    func webViewWebContentProcessDidTerminate(_: WKWebView) {
        trouble = "This page stopped working. Reload it to go on."
        ended()
    }

    /// What would open a window of its own opens here. An empty one, which a page
    /// fills later, would only take the place of the page.
    func webView(
        _ page: WKWebView, createWebViewWith _: WKWebViewConfiguration, for action: WKNavigationAction,
        windowFeatures _: WKWindowFeatures
    ) -> WKWebView? {
        if let address = action.request.url?.absoluteString, address != "about:blank",
            pageRefusal(address: address) == nil
        {
            page.load(action.request)
        }
        return nil
    }

    func webView(
        _: WKWebView, runOpenPanelWith wants: WKOpenPanelParameters, initiatedByFrame _: WKFrameInfo
    ) async -> [URL]? {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = wants.allowsMultipleSelection
        panel.canChooseDirectories = wants.allowsDirectories
        return await withCheckedContinuation { picked in
            panel.begin { picked.resume(returning: $0 == .OK ? panel.urls : nil) }
        }
    }
}

extension AppModel {
    /// The marked page goes with the message that is being written.
    func addMarkedToChat(from browser: BrowserModel) {
        browser.keepWords()
        guard let png = browser.marked?.png() else { return }
        let host = pageHost(address: browser.address)
        let name = host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
        let file = "\(name.isEmpty ? "page" : name).png"
        composer?.act { $0.attachPicture(name: file, mediaType: "image/png", bytes: png) }
        browser.endMarking()
        composer?.focus()
    }

    /// What is picked from the page goes to the composer of the chat beside it.
    func takePicks(of browser: BrowserModel) {
        browser.picked = { [weak self] in self?.addToChat($0, $1) }
    }

    /// The element that was picked goes with it too.
    private func addToChat(_ element: PageElement, _ words: String) {
        composer?.act { $0.attachElement(element: element, words: words) }
        composer?.focus()
    }
}

/// Follows the agents' own browser until it is let go of, as with a sign-out.
private final class AgentsFollowed: Sendable {
    let path: AgentPath

    init(path: AgentPath) { self.path = path }

    deinit { path.close() }
}

/// Hands what the agents ask of the page on to the main thread.
private final class SharedPage: BrowserPage {
    enum Asked: Sendable {
        case read(PageRead)
        case go(String, PageOpened)
    }

    private let hand: @MainActor @Sendable (Asked) -> Void

    init(_ hand: @escaping @MainActor @Sendable (Asked) -> Void) {
        self.hand = hand
    }

    func read(answer: PageRead) { Task { @MainActor in hand(.read(answer)) } }

    func go(address: String, answer: PageOpened) { Task { @MainActor in hand(.go(address, answer)) } }
}

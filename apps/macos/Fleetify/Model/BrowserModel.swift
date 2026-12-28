import AppKit
import FleetifyCore
import Observation
import WebKit

/// The browser beside the chats: one page for all sessions, for as long as its
/// view is open (`workspace/views/browser-view.tsx`).
///
/// A page gets nothing of the app's: no script is put into it that it could
/// call back with, and where it goes is asked of the core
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
        watches = []
        page?.stopLoading()
        page?.removeFromSuperview()
        page = nil
    }

    // MARK: Where it goes

    /// Opens what was typed: an address, or what is searched for.
    func go(_ typed: String) {
        let typed = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        if !typed.isEmpty { load(pageTarget(typed: typed)) }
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
        settings = BrowserSettings(bookmarks: settings.bookmarks, hasBar: hasBar, viewport: viewport)
        core.setSettings(settings: settings)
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
            guard let self else { return }
            let bits = picture?.tiffRepresentation.flatMap { NSBitmapImageRep(data: $0) }
            guard let png = bits?.representation(using: .png, properties: [:]) else {
                return say(Notice(text: "Couldn't save the screenshot"))
            }
            Task { [weak self, core] in
                switch await core.savePicture(png: png) {
                case .at(let path): self?.say(Notice(text: "Screenshot saved to Downloads", path: path))
                case .failed(let why): self?.say(Notice(text: "Couldn't save the screenshot: \(why)"))
                }
            }
        }
    }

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
        return pageMayLoad(address: address) ? .allow : .cancel
    }

    func webView(_: WKWebView, didCommit _: WKNavigation!) {
        (trouble, failedAt) = (nil, nil)
        arrived()
    }

    func webView(_: WKWebView, didFinish _: WKNavigation!) {
        named()
        findIcon()
        ended()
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

import FleetifyCore
import SwiftUI
import WebKit

/// A web page beside a chat (`workspace/views/browser-view.tsx`).
struct BrowserPane: View {
    let app: AppModel
    let chat: ChatModel
    let browser: BrowserModel

    @Environment(\.look) private var look

    private var wrong: Color { look.pick(dark: rgb(0xf87171), light: rgb(0xdc2626)) }

    var body: some View {
        VStack(spacing: 0) {
            BrowserBar(app: app, chat: chat, browser: browser).zIndex(1)
            if browser.settings.hasBar { bookmarks }
            if browser.page != nil, let why = browser.trouble { trouble(why) }
            if let notice = browser.notice { says(notice) }
            stage
            if browser.isPicking || browser.marked != nil {
                PageTools(app: app, browser: browser).frame(maxWidth: .infinity).clipped()
            }
        }
        .onAppear { app.takePicks(of: browser) }
        .task(id: Around(session: chat.session, isRunning: chat.status.running)) {
            browser.findServers(of: chat.session)
        }
    }

    /// What other dev servers may be known after.
    private struct Around: Equatable {
        let session: String
        let isRunning: Bool
    }

    private var bookmarks: some View {
        let kept = browser.settings.bookmarks
        return ScrollView(.horizontal) {
            HStack(spacing: 2) {
                if kept.isEmpty {
                    Line("No bookmarks yet — click the ☆ to add this page", 12)
                        .foregroundStyle(look.dim)
                        .padding(.horizontal, 4)
                }
                ForEach(kept, id: \.self) { address in
                    Press(address, radius: 6, hint: address) { browser.go(address) } content: { isHovered in
                        HStack(spacing: 5) {
                            Icon(.globe, 12).foregroundStyle(look.dim)
                            Line(pageHost(address: address), 12.5)
                                .foregroundStyle(isHovered ? look.high : look.med)
                        }
                        .fixedSize()
                        .padding(.horizontal, 8)
                        .frame(height: 24)
                        .background(box(6).fill(look.ink(isHovered ? 0.07 : 0)))
                    }
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 33)
        }
        .scrollIndicators(.never)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func trouble(_ why: String) -> some View {
        Paragraph(why, 12.5, leading: 1.45)
            .foregroundStyle(wrong)
            .padding(.horizontal, 14)
            .padding(.vertical, 7)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(wrong.opacity(look.isDark ? 0.1 : 0.05))
            .padding(.bottom, 1)
            .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func says(_ notice: BrowserModel.Notice) -> some View {
        HStack(spacing: 10) {
            Line(notice.text, 12.5).foregroundStyle(look.med)
            if let path = notice.path {
                Press("Show in Finder", radius: 6) { app.core.showFolder(folder: path) } content: { _ in
                    Line("Show in Finder", 12, .medium)
                        .foregroundStyle(look.high)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 2)
                        .background(box(6).fill(look.ink(0.08)))
                }
                .fixedSize()
            }
        }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, minHeight: 33)
        .background(look.ink(0.03))
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
        .comesIn(Motion.Easing.ease.animation(0.16), from: .zero)
    }

    // MARK: The page

    private var stage: some View {
        let width = pageWidths().first { $0.viewport == browser.settings.viewport }?.width
        let card = look.theme.color.surface.card
        return Group {
            if let page = browser.page {
                WebPageView(page: page).overlay {
                    if let marked = browser.marked { PageMarking(browser: browser, page: marked) }
                }
            } else {
                empty
            }
        }
        .frame(maxWidth: width.map { CGFloat($0) } ?? .infinity, maxHeight: .infinity)
        .background(card)
        .modifier(OnStage(isSized: width != nil))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(width == nil ? card : look.ink(0.04))
        .clipped()
    }

    @ViewBuilder
    private var empty: some View {
        if let why = browser.trouble {
            EmptyPane(icon: .globe, title: "Couldn't open the browser", text: why, tone: wrong) {}
        } else if browser.servers.isEmpty {
            EmptyPane(
                icon: .globe, title: "No page open",
                text: "Type a URL above and press Enter — a real browser loads right here."
            )
        } else {
            EmptyPane(
                icon: .globe, title: "No page open",
                text: "Open one of your dev servers, or type an address above."
            ) {
                Wrapped(gap: 6, isSnug: true, isCentered: true) {
                    ForEach(browser.servers.prefix(3), id: \.address) { server in
                        Press(server.host, radius: 7) { browser.go(server.address) } content: { isHovered in
                            HStack(spacing: 6) {
                                Icon(.server, 13)
                                Line(server.host, 12.5, .medium)
                            }
                            .foregroundStyle(look.high)
                            .padding(.horizontal, 10)
                            .frame(height: 28)
                            .background(box(7).fill(look.ink(isHovered ? 0.13 : 0.08)))
                        }
                        .fixedSize()
                    }
                }
                .padding(.top, 8)
            }
        }
    }
}

/// A page that isn't as wide as the view lies on it.
private struct OnStage: ViewModifier {
    let isSized: Bool

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        if isSized {
            content
                .overlay(Rectangle().stroke(look.line, lineWidth: 1).allowsHitTesting(false))
                .shadow(color: .black.opacity(0.35), radius: 12, y: 10)
                .padding(.vertical, 12)
        } else {
            content
        }
    }
}

/// Holds the page, which stays the same as the view around it comes and goes.
private struct WebPageView: NSViewRepresentable {
    let page: WKWebView

    @Environment(\.isUnderneath) private var isUnderneath

    func makeNSView(context _: Context) -> NSView { NSView() }

    func updateNSView(_ holder: NSView, context: Context) {
        if isUnderneath || !context.environment.isEnabled {
            // Not while SwiftUI is at its views.
            Task { if page.holdsKeyboard { page.window?.makeFirstResponder(nil) } }
        }
        guard page.superview !== holder else { return }
        page.removeFromSuperview()
        page.frame = holder.bounds
        page.autoresizingMask = [.width, .height]
        holder.addSubview(page)
    }
}

extension WKWebView {
    /// What is typed goes to the page.
    var holdsKeyboard: Bool {
        guard let first = window?.firstResponder as? NSView else { return false }
        return first === self || first.isDescendant(of: self)
    }
}

// MARK: The bar

/// The way back and forward, the address, and what else can be done.
private struct BrowserBar: View {
    let app: AppModel
    let chat: ChatModel
    let browser: BrowserModel

    @State private var place = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        let hasPage = browser.page != nil
        HStack(spacing: 0) {
            BrowserButton(name: "Back", icon: .arrowLeft, size: 15) { browser.back() }.disabled(!hasPage)
            BrowserButton(name: "Forward", icon: .arrowRight, size: 15) { browser.forward() }.disabled(!hasPage)
            BrowserButton(name: "Reload", icon: .rotate, size: 14, stroke: 1.9) { browser.reload() }
            AddressField(app: app, browser: browser, bar: place)
                .padding(.leading, 6)
                .padding(.trailing, 8)
            PickButton(app: app, browser: browser, bar: place).disabled(!hasPage)
            menu("Servers", .server, 1.75, .servers)
            menu("More", .ellipsis, 1.9, .more)
        }
        .padding(.leading, 10)
        .padding(.trailing, 8)
        .frame(height: 37)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1).zIndex(-1) }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }

    private func menu(_ name: String, _ icon: Glyph, _ stroke: CGFloat, _ which: BrowserMenu.Which) -> some View {
        MenuOpener(app: app, which: which, bar: place) { isOpen, open in
            BrowserButton(name: name, icon: icon, size: 15, stroke: stroke, isOn: isOpen) {
                if which == .servers { browser.findServers(of: chat.session) }
                open()
            }
        }
    }
}

/// Opens a menu of the browser under the bar, and closes it.
private struct MenuOpener<Content: View>: View {
    let app: AppModel
    let which: BrowserMenu.Which
    let bar: CGRect
    @ViewBuilder let content: (_ isOpen: Bool, _ open: @escaping @MainActor () -> Void) -> Content

    @State private var place = CGRect.zero

    var body: some View {
        let isOpen = if case .browser(which, _, _) = app.menu { true } else { false }
        content(isOpen) {
            if isOpen { app.closeMenu() } else { app.open(.browser(which, by: place, of: bar)) }
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

/// A button of the bar, 30 by 28 points.
private struct BrowserButton: View {
    let name: String
    let icon: Glyph
    let size: CGFloat
    var stroke: CGFloat = 1.75
    var isOn = false
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(name, radius: 7, hint: name, action: action) { isHovered in
            let isLit = isEnabled && (isHovered || isOn)
            Icon(icon, size, stroke: stroke)
                .foregroundStyle(!isEnabled ? look.ghost : isLit ? look.high : look.med)
                .frame(width: 30, height: 28)
                .background(box(7).fill(look.ink(isLit ? 0.08 : 0)))
        }
    }
}

/// Has the user pick an element of the page. What a press on one does is behind
/// the arrow at its corner.
private struct PickButton: View {
    let app: AppModel
    let browser: BrowserModel
    let bar: CGRect

    @State private var isHovered = false
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    private var hint: String {
        if browser.isPicking || browser.marked != nil { return "Cancel select" }
        let mode = browser.settings.picks
        if mode == .ask { return "Select an element → composer" }
        let name = pagePickModes().first { $0.mode == mode }?.name ?? ""
        return "Select: each click copies (\(name))"
    }

    var body: some View {
        let isOn = browser.isPicking || browser.marked != nil
        let blue = rgb(0x4c8dff)
        Press("Select an element", radius: 7, hint: hint) { browser.turnPicking() } content: { isHovered in
            let isLit = isEnabled && isHovered
            Icon(.mousePointer, 15, stroke: 1.75)
                .foregroundStyle(isOn ? blue : !isEnabled ? look.ghost : isLit ? look.high : look.med)
                .frame(width: 30, height: 28)
                .background(box(7).fill(isOn ? blue.opacity(0.18) : look.ink(isLit ? 0.08 : 0)))
        }
        .overlay(alignment: .bottomTrailing) {
            MenuOpener(app: app, which: .picks, bar: bar) { isOpen, open in
                Press("Select mode", radius: 4, hint: "Select mode", action: open) { isOver in
                    Icon(.chevronDown, 9)
                        .foregroundStyle(isOver || isOpen ? look.high : look.dim)
                        .frame(width: 12, height: 12)
                        .background(box(4).fill(look.theme.color.surface.card))
                        .overlay(box(4).strokeBorder(look.line, lineWidth: 1))
                }
                .opacity(isEnabled && (isHovered || isOpen) ? 1 : 0)
            }
            .padding(.bottom, 2)
        }
        .hovers($isHovered)
    }
}

/// Where the page is. A click on it lets the user write where to go.
private struct AddressField: View {
    /// Narrower than this, the bar has no room for what is rarely used.
    private static let roomy: CGFloat = 360

    let app: AppModel
    @Bindable var browser: BrowserModel
    let bar: CGRect

    @State private var isHovered = false
    @FocusState private var isWriting: Bool
    @Environment(\.look) private var look

    var body: some View {
        let hasRoom = bar.width >= Self.roomy
        let isQuiet = !isHovered && !isWriting
        HStack(spacing: 2) {
            if hasRoom {
                MenuOpener(app: app, which: .history, bar: bar) { isOpen, open in
                    button("History & bookmarks", isOn: isOpen, action: open) { Icon(.history, 14) }
                        .opacity(isQuiet && !isOpen ? 0 : 1)
                }
            }
            field
            if hasRoom, !browser.address.isEmpty {
                let isMarked = browser.isMarked
                button(isMarked ? "Remove bookmark" : "Bookmark", isOn: isMarked) {
                    browser.turnBookmark()
                } content: {
                    if isMarked { FilledStar() } else { Icon(.star, 13) }
                }
                .opacity(isQuiet && !isMarked ? 0 : 1)
            }
            button("Open in your browser") {
                openPage(browser.address)
            } content: {
                Icon(.externalLink, 14, stroke: 1.75)
            }
            .disabled(browser.address.isEmpty)
        }
        .padding(.horizontal, 3)
        .frame(height: 28)
        .background(box(8).fill(look.ink(isWriting ? 0.08 : 0.075)))
        .overlay(box(8).strokeBorder(look.ink(isWriting ? 0.22 : 0), lineWidth: 1).allowsHitTesting(false))
        .moves(Motion.Easing.ease.animation(0.14), with: isQuiet)
        .hovers($isHovered)
        .overlay(alignment: .topLeading) {
            if isWriting, browser.isTyping, !browser.address.trimmingCharacters(in: .whitespaces).isEmpty {
                suggestions.offset(y: 34)
            }
        }
    }

    private var field: some View {
        let shows = !isWriting && !browser.address.isEmpty
        return TextField("", text: $browser.written)
            .textFieldStyle(.plain)
            .font(.geist(13.5))
            .foregroundStyle(shows ? Color.clear : look.high)
            .tint(look.high)
            .focused($isWriting)
            .accessibilityLabel("Address")
            .onSubmit {
                let typed = browser.address
                isWriting = false
                browser.go(typed)
            }
            .overlay(alignment: isWriting ? .leading : .center) {
                Group {
                    if shows {
                        let now = pageAddress(address: browser.address)
                        Text(said((now.host, look.high), (now.rest, look.dim))).tracking(-0.005 * 13.5)
                    } else if browser.address.isEmpty {
                        Text(verbatim: "Search or enter URL").foregroundStyle(look.dim)
                    }
                }
                .font(.geist(13.5))
                .lineLimit(1)
                .truncationMode(.tail)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            .padding(.horizontal, 6)
            .frame(maxHeight: .infinity)
            .contentShape(Rectangle())
            .onTapGesture { isWriting = true }
            .onChange(of: isWriting) {
                browser.isWriting = isWriting
                // All of it, as in a browser: what is typed goes in its place.
                guard isWriting else { return }
                Task { (NSApplication.shared.keyWindow?.firstResponder as? NSTextView)?.selectAll(nil) }
            }
    }

    private func button(
        _ name: String, isOn: Bool = false, action: @escaping @MainActor () -> Void,
        @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        AddressButton(name: name, isOn: isOn, action: action, content: content)
    }

    private var suggestions: some View {
        let typed = browser.address.trimmingCharacters(in: .whitespacesAndNewlines)
        let isAddress = isPageAddress(typed: typed)
        var query = said((typed, look.high))
        query.font = .geist(13.5, .medium)
        return VStack(spacing: 0) {
            BrowserRow(
                icon: isAddress ? .globe : .search,
                name: said((isAddress ? "Go to " : "Search Google for ", nil)) + query, label: typed
            ) { go(typed) }
            ForEach(browser.suggested, id: \.address) { visit in
                BrowserRow(icon: .globe, name: said((visit.title, nil)), label: visit.title, note: visit.host) {
                    go(visit.address)
                }
            }
        }
        .padding(5)
        .float(look)
        .comesIn(Motion.Easing.settle.animation(0.14), from: CGSize(width: 0, height: 3), anchor: .topLeading)
    }

    private func go(_ target: String) {
        isWriting = false
        browser.go(target)
    }
}

private struct AddressButton<Content: View>: View {
    let name: String
    let isOn: Bool
    let action: @MainActor () -> Void
    @ViewBuilder let content: () -> Content

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(name, radius: 6, hint: name, action: action) { isHovered in
            let isLit = isEnabled && (isHovered || isOn)
            content()
                .foregroundStyle(isLit ? look.high : look.med)
                .frame(width: 24, height: 22)
                .background(box(6).fill(look.ink(isLit ? 0.09 : 0)))
        }
        .opacity(isEnabled ? 1 : 0.35)
    }
}

/// The star of a page that is a bookmark.
private struct FilledStar: View {
    var body: some View {
        Icon(.star, 13).background(StarShape().padding(1.5))
    }
}

private struct StarShape: Shape {
    func path(in place: CGRect) -> Path {
        let (middle, reach) = (CGPoint(x: place.midX, y: place.midY), place.width / 2)
        let points = (0..<10).map { nth in
            let angle = Double(nth) * .pi / 5 - .pi / 2
            let far = nth.isMultiple(of: 2) ? reach : reach * 0.5
            return CGPoint(x: middle.x + far * cos(angle), y: middle.y + far * sin(angle))
        }
        return Path { path in
            path.move(to: points[0])
            for point in points.dropFirst() { path.addLine(to: point) }
            path.closeSubpath()
        }
    }
}

/// Words on one line, some of them in a colour of their own.
private func said(_ parts: (String, Color?)...) -> AttributedString {
    parts.reduce(into: AttributedString()) { whole, part in
        var words = AttributedString(part.0)
        words.foregroundColor = part.1
        whole += words
    }
}

// MARK: Its menus

/// A row that leads to a page.
private struct BrowserRow: View {
    let icon: Glyph?
    let name: AttributedString
    /// What it is for who can't see it.
    let label: String
    var note: String?
    /// Whether a server is the one that shows, where it is one.
    var isShown: Bool?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(label, radius: 7, action: action) { isHovered in
            HStack(spacing: 8) {
                if let isShown {
                    Circle().fill(isShown ? rgb(0x3fb950) : look.ink(0.3)).frame(width: 7, height: 7)
                }
                if let icon { Icon(icon, 14).foregroundStyle(look.dim) }
                Text(name)
                    .font(.geist(13.5))
                    .foregroundStyle(look.ink(0.92))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let note {
                    Words(note, 12.5).foregroundStyle(look.dim).modifier(AsWideAs(most: 140))
                }
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.085 : 0)))
        }
    }
}

/// What the browser knows, and what can be done with its page.
struct BrowserMenu: View {
    enum Which: Equatable {
        case history, picks, servers, more
    }

    let app: AppModel
    let which: Which

    @State private var query = ""
    @State private var isAdding = false
    @State private var added = ""
    @Environment(\.look) private var look

    static func width(of which: Which, _ browser: BrowserModel?) -> CGFloat {
        switch which {
        case .history: 300
        // Its note, or the servers.
        case .servers: browser?.servers.isEmpty == false ? 300 : 400
        case .picks, .more: 248
        }
    }

    var body: some View {
        if let browser = app.workspace.browser {
            AtMost(height: 350) {
                VStack(alignment: .leading, spacing: 0) {
                    switch which {
                    case .history: history(browser)
                    case .picks: picks(browser)
                    case .servers: servers(browser)
                    case .more: more(browser)
                    }
                }
            }
        }
    }

    // MARK: Pages

    @ViewBuilder
    private func history(_ browser: BrowserModel) -> some View {
        let known = browser.core.pages(query: query)
        MenuField(icon: .search, hint: "Search", text: $query)
        if !known.bookmarks.isEmpty {
            caption("Bookmarks")
            ForEach(known.bookmarks, id: \.self) { address in
                BrowserRow(icon: .star, name: said((address, nil)), label: address) { go(address, browser) }
            }
        }
        visits("Last 7 days", known.recent, browser)
        visits("Older", known.older, browser)
        if known.recent.isEmpty, known.older.isEmpty { note("No history yet") }
    }

    @ViewBuilder
    private func visits(_ name: String, _ visits: [PageVisit], _ browser: BrowserModel) -> some View {
        if !visits.isEmpty {
            caption(name)
            ForEach(visits, id: \.address) { visit in
                BrowserRow(icon: .globe, name: said((visit.title, nil)), label: visit.title) {
                    go(visit.address, browser)
                }
            }
        }
    }

    @ViewBuilder
    private func servers(_ browser: BrowserModel) -> some View {
        let now = browser.address.trimmingSuffix("/")
        caption("Servers")
        if browser.servers.isEmpty {
            note("No dev server found yet. Start one in the terminal, or add its address.")
        }
        ForEach(browser.servers, id: \.address) { server in
            BrowserRow(
                icon: nil, name: said((server.name, nil)), label: server.name, note: server.host,
                isShown: server.address.trimmingSuffix("/") == now
            ) { go(server.address, browser) }
        }
        MenuLine()
        if isAdding {
            MenuField(icon: .server, hint: "localhost:3000", text: $added) {
                guard let session = app.beside?.session, !added.trimmingCharacters(in: .whitespaces).isEmpty else {
                    return
                }
                app.closeMenu()
                browser.addServer(added, to: session)
            }
        } else {
            MenuRow("Add server") { isAdding = true }
        }
    }

    private func go(_ address: String, _ browser: BrowserModel) {
        app.closeMenu()
        browser.go(address)
    }

    private func caption(_ name: String) -> some View {
        Line(name, 12, .medium).foregroundStyle(look.dim).padding(.horizontal, 10).frame(height: 26)
    }

    private func note(_ text: String) -> some View {
        Paragraph(text, 12.5).foregroundStyle(look.dim).padding(.horizontal, 10).padding(.vertical, 6)
    }

    private func picks(_ browser: BrowserModel) -> some View {
        ForEach(pagePickModes(), id: \.name) { choice in
            MenuRow(choice.name, ends: choice.mode == browser.settings.picks ? [.tick] : []) {
                app.closeMenu()
                browser.pick(by: choice.mode)
            }
        }
    }

    // MARK: What can be done

    @ViewBuilder
    private func more(_ browser: BrowserModel) -> some View {
        switch app.menuPage {
        case .viewport: viewports(browser)
        case .moreBrowser: settings(browser)
        default: main(browser)
        }
    }

    private func main(_ browser: BrowserModel) -> some View {
        let (hasPage, address) = (browser.page != nil, browser.address)
        let shown = pageWidths().first { $0.viewport == browser.settings.viewport }
        return MenuPageView {
            Group {
                act("Copy link") { copyToPasteboard(address) }.disabled(address.isEmpty)
                act("Save screenshot") { browser.savePicture() }.disabled(!hasPage)
                act("Open in your browser") { openPage(address) }.disabled(address.isEmpty)
                act("Hard Reload") { browser.reloadWhole() }.disabled(!hasPage)
            }
            MenuLine()
            MenuRow("Viewport", ends: [.note(shown?.name ?? ""), .more]) { app.menuPage = .viewport }
            act("Show dev server logs") { app.workspace.open(.terminal) }
                .disabled(!app.workspaceViews.contains { $0.view == .terminal })
            MenuRow("More settings", ends: [.more]) { app.menuPage = .moreBrowser }
            MenuLine()
            MenuRow("Clear browsing data", isDanger: true) {
                app.closeMenu()
                browser.clearData()
            }
            .disabled(!hasPage)
        }
    }

    private func viewports(_ browser: BrowserModel) -> some View {
        MenuPageView {
            MenuRow.back("Viewport") { app.menuPage = .main }
            MenuLine()
            ForEach(pageWidths(), id: \.name) { width in
                let size: [MenuRow.End] = width.width.map { [.note("\($0)")] } ?? []
                let isShown = width.viewport == browser.settings.viewport
                MenuRow(width.name, ends: size + (isShown ? [.tick] : [])) {
                    app.closeMenu()
                    browser.show(as: width.viewport)
                }
            }
        }
    }

    private func settings(_ browser: BrowserModel) -> some View {
        MenuPageView {
            MenuRow.back("More settings") { app.menuPage = .main }
            MenuLine()
            BarSwitch(isOn: browser.settings.hasBar) { browser.turnBar() }
            act("Developer tools") { browser.inspect() }.disabled(browser.page == nil)
            act("Clear history") { browser.core.forgetHistory() }
            act("Close browser") { app.workspace.change { $0.closeView(view: .browser) } }
        }
    }

    private func act(_ name: String, _ action: @escaping @MainActor () -> Void) -> MenuRow {
        MenuRow(name) {
            app.closeMenu()
            action()
        }
    }
}

/// Whether the bookmarks show under the address.
private struct BarSwitch: View {
    let isOn: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("Show bookmark bar", radius: 7, action: turn) { isHovered in
            HStack(spacing: 8) {
                Words("Show bookmark bar", 13.5)
                    .foregroundStyle(look.ink(0.92))
                    .frame(maxWidth: .infinity, alignment: .leading)
                ZStack(alignment: .leading) {
                    Capsule().fill(isOn ? look.high : look.ink(0.2))
                    Circle()
                        .fill(isOn ? look.theme.color.surface.card : .white)
                        .shadow(color: .black.opacity(0.25), radius: 1, y: 1)
                        .frame(width: 12, height: 12)
                        .offset(x: isOn ? 14 : 2)
                }
                .frame(width: 28, height: 16)
                .moves(Motion.Easing.ease.animation(0.14), with: isOn)
            }
            .padding(.horizontal, 10)
            .frame(height: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.085 : 0)))
        }
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

/// A field in a menu, which has the keyboard as it comes.
private struct MenuField: View {
    let icon: Glyph
    let hint: String
    @Binding var text: String
    var entered: @MainActor () -> Void = {}

    @FocusState private var isInField: Bool
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            Icon(icon, 13).foregroundStyle(look.dim)
            TextField("", text: $text, prompt: Text(verbatim: hint).foregroundStyle(look.dim))
                .textFieldStyle(.plain)
                .font(.geist(13))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isInField)
                .accessibilityLabel(hint)
                .onSubmit(entered)
        }
        .padding(.horizontal, 9)
        .frame(height: 28)
        .background(box(8).fill(look.ink(0.06)))
        .overlay(box(8).strokeBorder(look.ink(isInField ? 0.22 : 0), lineWidth: 1).allowsHitTesting(false))
        .padding(EdgeInsets(top: 2, leading: 2, bottom: 5, trailing: 2))
        .onAppear { isInField = true }
    }
}

extension String {
    fileprivate func trimmingSuffix(_ end: String) -> String { hasSuffix(end) ? String(dropLast(end.count)) : self }
}

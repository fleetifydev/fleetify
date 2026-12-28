import AppKit
import FleetifyCore
import SwiftUI

/// One session's chat (`chat/chat-view.tsx`), without its header, which is the
/// window's top row there.
struct ChatPage: View {
    let app: AppModel
    let chat: ChatModel
    /// It is on the page of an agent in front of Fleet's map, which has a header
    /// of its own.
    let isInside: Bool
    /// How wide it is as one of several that are side by side.
    let room: CGFloat?

    /// How much of the way from the middle of the page to its end is behind the
    /// composer, and how much of the greeting over it shows. Another chat goes on
    /// from where the last one had it.
    @State private var docked: CGFloat
    @State private var greets: CGFloat
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(app: AppModel, chat: ChatModel, isInside: Bool = false, room: CGFloat? = nil) {
        (self.app, self.chat, self.isInside, self.room) = (app, chat, isInside, room)
        let isLanding = chat.status.isLanding
        _docked = State(initialValue: isLanding ? 0 : 1)
        _greets = State(initialValue: isLanding ? 1 : 0)
    }

    var body: some View {
        // Only a chat of its own that has a session has details.
        let hasDetails = app.showsDetails && !isInside && chat.draft == nil
        // One of several has them in a column, if its chat keeps some room.
        let floats = room.map { $0 < DetailsPanel.width + 280 } ?? app.showsWorkspace
        LandingPage(app: app, chat: chat, isInside: isInside, docked: docked, greets: greets)
            .padding(.trailing, hasDetails && !floats ? DetailsPanel.width : 0)
            .moves(Motion.Easing.snap.animation(0.28), with: hasDetails && !floats)
            .onChange(of: chat.status.isLanding) { _, isLanding in
                let ease = Motion.Easing.ease
                withAnimation(reduceMotion ? nil : ease.animation(0.3)) { docked = isLanding ? 0 : 1 }
                withAnimation(reduceMotion ? nil : ease.animation(0.25)) { greets = isLanding ? 1 : 0 }
            }
            .overlay(alignment: .top) { if !isInside { HeaderCover() } }
            .overlay(alignment: .topTrailing) {
                if hasDetails {
                    GeometryReader { page in
                        DetailsPanel(app: app, chat: chat, floats: floats, page: page.size.height)
                            .id(ObjectIdentifier(chat))
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
                    }
                }
            }
            .shows(chat, of: app)
    }
}

extension View {
    /// Gives what is in here a conversation, and follows that meanwhile.
    func shows(_ chat: ChatModel, of app: AppModel) -> some View {
        environment(app)
            .environment(chat)
            .environment(\.pageTexts, chat.texts)
            .environment(\.chatReads, app.chatReads)
            .environment(\.chatType, app.chatReads.style.type)
            .followsLinks(of: app)
            .task(id: ObjectIdentifier(chat)) { await chat.follow() }
    }

    /// Opens what a link in here leads to.
    func followsLinks(of app: AppModel) -> some View {
        environment(\.followLink) { [weak app] link in
            switch link {
            case .external(let address):
                // The core lets through what leads to a page or to a mail.
                if let url = URL(string: address) { NSWorkspace.shared.open(url) }
            case .file(let file): app?.openFile(file.path, line: file.line)
            case .anchor, .blocked: break
            }
        }
    }
}

extension View {
    /// Puts this in the middle of the page, where the messages are. The page's
    /// bar has 4 points of its own.
    fileprivate func inColumn() -> some View { modifier(InColumn()) }
}

private struct InColumn: ViewModifier {
    @Environment(\.chatReads) private var reads

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, 32)
            .frame(maxWidth: reads.style.column + 64)
            .frame(maxWidth: .infinity)
            .padding(.trailing, 4)
    }
}

/// The messages (`chat/chat-messages.tsx`).
struct Transcript<Over: View, Under: View>: View {
    let chat: ChatModel
    /// No header lies over it.
    var isBare = false
    /// It is what an agent does that another one started, beside the chat.
    var isRun = false
    /// What is over the messages, and under them.
    @ViewBuilder let over: Over
    @ViewBuilder let under: Under

    @Environment(\.look) private var look

    var body: some View {
        GeometryReader { page in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    over
                    if chat.hidden > 0 { EarlierButton(chat: chat) }
                    ForEach(chat.shown, id: \.id) { message in
                        MessageView(message: message)
                            .equatable()
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .environment(\.textPath, TextPath(part: message.id))
                            .modifier(PlacedAsk(chat: chat, message: message))
                    }
                    if let live = chat.shownLive {
                        LiveAnswerView(answer: live)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .environment(\.textPath, TextPath(part: ChatModel.live))
                    }
                    ForEach(Array(chat.status.progress.enumerated()), id: \.offset) { ProgressLine(progress: $1) }
                    under
                }
                .inColumn()
                .padding(.top, isBare ? 24 : 68)
                .padding(.bottom, 8)
                .frame(minHeight: page.size.height, alignment: .top)
                .background(SelectionArea(texts: chat.texts, scroll: chat.scroll))
                .coordinateSpace(.named(PageScroll.space))
            }
            .scrollIndicators(.never)
        }
        .overlay(alignment: .top) { if isBare { fade(from: .bottom, to: .top) } }
        .overlay(alignment: .bottom) { fade(from: .top, to: .bottom) }
        .overlay(alignment: .topTrailing) { PageThumb(place: chat.scroll.place) }
        .overlay(alignment: .topLeading) { if !isRun { OutlineMarks(chat: chat) } }
    }

    /// What goes out at an end fades, but the page's bar does not.
    private func fade(from start: UnitPoint, to end: UnitPoint) -> some View {
        let card = look.theme.color.surface.card
        return LinearGradient(colors: [card.opacity(0), card], startPoint: start, endPoint: end)
            .frame(height: 16)
            .inColumn()
            .allowsHitTesting(false)
    }
}

extension Transcript where Over == EmptyView, Under == EmptyView {
    init(chat: ChatModel, isBare: Bool = false) {
        self.init(chat: chat, isBare: isBare) {
        } under: {
        }
    }
}

/// Shows more of the messages before those that show.
private struct EarlierButton: View {
    let chat: ChatModel

    @Environment(\.look) private var look

    var body: some View {
        let hidden = chat.hidden
        let more = min(hidden, ChatModel.more)
        let says = "Show \(more) earlier message\(hidden == 1 ? "" : "s")" + (hidden > more ? " · \(hidden) hidden" : "")
        Press(says, radius: 7) {
            chat.showEarlier()
        } content: { isHovered in
            Line(says, Typography.Size.s12)
                .foregroundStyle(isHovered ? look.high : look.med)
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .onCard(radius: 7, look.ink(isHovered ? 0.09 : 0.05), line: look.line)
        }
        .fixedSize()
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
        .padding(.bottom, 16)
    }
}

// MARK: The header

/// What keeps the header's line readable over what is scrolled under it. The
/// React UI blurs that; here, the surface covers it, as there for who wants less
/// transparency.
struct HeaderCover: View {
    @Environment(\.look) private var look

    var body: some View {
        let card = look.theme.color.surface.card
        VStack(spacing: 0) {
            card.frame(height: 34)
            LinearGradient(colors: [card, card.opacity(0)], startPoint: .top, endPoint: .bottom)
                .frame(height: 10)
        }
        .allowsHitTesting(false)
    }
}

/// What is over a chat: its name, and the ways to what is beside it.
struct ChatHead: View {
    let app: AppModel
    let chat: ChatModel
    /// How wide the window is.
    let window: CGFloat
    /// What is open beside it.
    let workspace: WorkspaceModel
    /// It is this one of several that are side by side.
    var pane: PaneModel?

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            ChatHeader(app: app, chat: chat, window: window)
            Spacer(minLength: 0)
            ServerChipView(app: app, chat: chat).layoutPriority(1)
            if chat.draft == nil {
                WorkspaceButton(name: "Share session", icon: .share, size: 16, isOn: app.sharing != nil) {
                    app.share(chat.session)
                }
                WorkspaceButton(
                    name: app.showsDetails ? "Hide session details" : "Show session details",
                    icon: .list, size: 16, isOn: app.showsDetails
                ) { app.showsDetails.toggle() }
            }
            if !workspace.now.isOpen { WorkspaceButtons(app: app) }
            if let pane {
                Press("Close pane", radius: 5, hint: "Close pane") {
                    app.closePane(pane.id)
                } content: { isHovered in
                    Icon(.x, 12, stroke: 2.25)
                        .foregroundStyle(isHovered ? look.high : look.low)
                        .frame(width: 22, height: 22)
                        .background(box(5).fill(look.ink(isHovered ? 0.08 : 0)))
                }
            }
        }
        .padding(.trailing, 10)
    }
}

/// The session's name in the window's top row, and its menu.
struct ChatHeader: View {
    let app: AppModel
    let chat: ChatModel
    /// How wide the window is.
    let window: CGFloat

    @State private var isHovered = false
    @State private var place = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        // Read again when the list changes: that is where a new name shows.
        let _ = app.list.entries
        let shown = app.name(of: chat)
        let isOpen = app.menu.map(isMenu) ?? false
        HStack(spacing: 2) {
            if chat.isRenaming {
                NameField(app: app, chat: chat)
                    .frame(width: min(max(window * 0.3, 160), 420))
            } else {
                Press("Rename session", radius: 5, hint: "Rename session") {
                    app.startRenaming()
                } content: { _ in
                    Line(shown, Typography.Size.s14, .medium, spacing: -0.01).foregroundStyle(look.high)
                }
                .modifier(AsWideAs(most: window * 0.46))
            }
            Press("Session menu", radius: 5, hint: "Session menu") {
                app.openChatMenu(at: CGPoint(x: place.minX, y: place.maxY + 6))
            } content: { isHovered in
                Icon(.chevronDown, 14)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 20, height: 20)
                    .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            }
        }
        .padding(.leading, 8)
        .padding(.trailing, 4)
        .frame(height: 28)
        .background {
            box(7)
                .fill(look.ink(isHovered || isOpen ? 0.06 : 0))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered || isOpen)
        }
        .onHover { isHovered = $0 }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
            place = $0
            chat.head = $0
        }
        .padding(.leading, -8)
        .frame(height: 44)
    }

    private func isMenu(_ menu: Menu) -> Bool {
        switch menu {
        case .session(let session, _): session.isInChat
        case .draft: true
        default: false
        }
    }
}

/// The session's name while it is changed.
private struct NameField: View {
    let app: AppModel
    @Bindable var chat: ChatModel

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        // With the keyboard, AppKit selects all of it.
        TextField("", text: $chat.typedName)
            .textFieldStyle(.plain)
            .font(.geist(Typography.Size.s14, .medium))
            .foregroundStyle(look.high)
            .tint(look.high)
            .focused($isFocused)
            .onAppear { isFocused = true }
            .onSubmit { app.keepName() }
            .onChange(of: isFocused) { if !isFocused { app.keepName() } }
            .accessibilityLabel("Session name")
    }
}

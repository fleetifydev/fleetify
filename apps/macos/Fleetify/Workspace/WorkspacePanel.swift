import FleetifyCore
import SwiftUI

/// What is open beside a chat, in tabs (`workspace/panes/tabs.tsx`).
struct WorkspacePanel: View {
    let app: AppModel
    let chat: ChatModel
    /// How high the window is.
    let window: CGFloat
    let workspace: WorkspaceModel

    @Environment(\.look) private var look

    var body: some View {
        let card = look.theme.color.surface.card
        VStack(spacing: 0) {
            WorkspaceBar(app: app, workspace: workspace)
            Group {
                switch workspace.now.front {
                case nil: LaunchList(app: app, window: window)
                case .agent: AgentPane(app: app, chat: chat, workspace: workspace).modifier(ViewComes())
                case .terminal:
                    Group {
                        if let shells = workspace.shells[chat.session] {
                            TerminalsPane(app: app, shells: shells, letters: workspace.letters).id(shells.session)
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) {
                        let draft = chat.draft
                        workspace.needShells(of: chat.session, folder: { [weak draft] in draft?.here }) {
                            app.sessions.facts(sessionId: $0) == nil
                        }
                    }
                case .files:
                    Group {
                        if let files = workspace.files, files.session == chat.session {
                            FilesPane(app: app, files: files).id(ObjectIdentifier(files))
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) { workspace.needFiles(of: chat.session) }
                case .changes:
                    Group {
                        if let changes = workspace.changes, changes.session == chat.session {
                            ChangesPane(app: app, chat: chat, changes: changes).id(ObjectIdentifier(changes))
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) { workspace.needChanges(of: chat.session) }
                case .memories:
                    Group {
                        if let memories = workspace.memories, memories.session == chat.session {
                            MemoriesPane(app: app, chat: chat, memories: memories).id(ObjectIdentifier(memories))
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) { workspace.needMemories(of: chat.session) }
                case .tasks:
                    Group {
                        if let tasks = workspace.tasks, tasks.session == chat.session {
                            TasksPane(app: app, chat: chat, tasks: tasks)
                                .onDisappear { workspace.letGo(of: tasks) }
                                .id(ObjectIdentifier(tasks))
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) { workspace.needTasks(of: chat.session) }
                case .sideChat:
                    Group {
                        if let side = workspace.side, side.session == chat.session {
                            SideChatPane(app: app, chat: chat, side: side).id(ObjectIdentifier(side))
                        } else {
                            Color.clear
                        }
                    }
                    .modifier(ViewComes())
                    .onChange(of: chat.session, initial: true) { workspace.needSide(of: chat.session) }
                case .browser:
                    Group {
                        if let browser = workspace.browser {
                            BrowserPane(app: app, chat: chat, browser: browser)
                        } else {
                            Color.clear.onAppear { workspace.needBrowser() }
                        }
                    }
                    .modifier(ViewComes())
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(card)
        .overlay(alignment: .leading) { look.line.frame(width: 1) }
    }
}

/// A view that comes to the front.
private struct ViewComes: ViewModifier {
    func body(content: Content) -> some View {
        content.comesIn(Motion.Easing.ease.animation(0.18), from: CGSize(width: 0, height: 3))
    }
}

/// The tabs, and what is done with all of it.
private struct WorkspaceBar: View {
    let app: AppModel
    let workspace: WorkspaceModel

    @State private var more = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        let now = workspace.now
        let isMenu = if case .views = app.menu { true } else { false }
        HStack(spacing: 4) {
            ScrollViewReader { place in
                ScrollView(.horizontal) {
                    HStack(spacing: 4) {
                        ForEach(now.views, id: \.self) { view in
                            WorkspaceTab(workspace: workspace, view: view, isFront: now.front == view)
                        }
                    }
                }
                .scrollIndicators(.never)
                // The one in front is in sight, also where there is no room for all.
                .onChange(of: now.front, initial: true) { if let front = now.front { place.scrollTo(front) } }
            }
            // As wide as its tabs, where there is that much room.
            .modifier(AsWideAs(most: .infinity))
            .layoutPriority(1)
            if !now.views.isEmpty {
                Press("Open another view", radius: 7, hint: "Open another view") {
                    app.turnViews(by: more, below: 4)
                } content: { isHovered in
                    let isOn = isHovered || isMenu
                    Icon(.plus, 14)
                        .foregroundStyle(isOn ? look.high : look.dim)
                        .frame(width: 26, height: 26)
                        .background(box(7).fill(look.ink(isOn ? 0.08 : 0)))
                }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { more = $0 }
            }
            Spacer(minLength: 0)
            if now.front == .terminal { TerminalOptions(app: app) }
            if now.front == .memories, let memories = workspace.memories, memories.look != nil {
                WorkspaceButton(
                    name: "New memory", icon: .plus, size: 16, isOn: memories.editors[MemoriesModel.new] != nil
                ) { memories.turnNew() }
                ReadAgain(memories: memories)
            }
            if now.front == .tasks, let tasks = workspace.tasks, !tasks.now.finished.isEmpty {
                WorkspaceButton(name: "Clear finished", icon: .trash, size: 15) { tasks.clearFinished() }
            }
            if now.front == .sideChat, let side = workspace.side, !side.turns.isEmpty {
                WorkspaceButton(name: "New side chat", icon: .rotateBack, size: 15) { side.clear() }
            }
            // Inside of an agent on Fleet's map there is no more room, nor beside one
            // of several chats.
            if now.inside == nil, !app.isSplit {
                WorkspaceButton(
                    name: now.isWide ? "Back to the side" : "Full size", icon: now.isWide ? .minimize : .maximize,
                    size: 15, isOn: now.isWide
                ) { workspace.change { $0.turnWide() } }
            }
            WorkspaceButton(name: "Hide panel", icon: .panelRight, size: 16, isOn: true) {
                workspace.change { $0.close() }
            }
        }
        .padding(.leading, 10)
        .padding(.trailing, 8)
        .frame(height: 43)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }
}

/// Reads the memories again.
private struct ReadAgain: View {
    let memories: MemoriesModel

    @Environment(\.look) private var look

    var body: some View {
        if memories.look?.isLoading == true {
            GoingRound(icon: .refresh, size: 14, takes: 0.8).foregroundStyle(look.dim).frame(width: 28, height: 28)
        } else {
            WorkspaceButton(name: "Refresh", icon: .refresh, size: 14) { memories.read() }
        }
    }
}

/// The button of the terminals' menu.
private struct TerminalOptions: View {
    let app: AppModel

    @State private var place = CGRect.zero

    var body: some View {
        let isOpen = if case .terminal = app.menu { true } else { false }
        WorkspaceButton(name: "Terminal options", icon: .ellipsis, size: 16, isOn: isOpen) {
            app.turnTerminalMenu(by: place)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

private struct WorkspaceTab: View {
    let workspace: WorkspaceModel
    let view: WorkspaceView
    let isFront: Bool

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        // The files' has the name of the one that shows.
        let file = view == .files ? workspace.files?.file?.name : nil
        // The browser's has that of its page.
        let page = view == .browser ? workspace.browser : nil
        let name = file ?? page?.title
        Press(view.name, radius: 9, pointer: .arrow) {
            workspace.change { $0.show(view: view) }
        } content: { _ in
            HStack(spacing: 8) {
                if let icon = page?.icon {
                    Image(nsImage: icon).resizable().scaledToFit().frame(width: 15, height: 15).clipShape(box(3))
                } else {
                    Icon(file == nil ? view.icon : .file, 14, stroke: 1.75)
                }
                Line(name ?? view.name, 13.5).modifier(AsWideAs(most: 180))
            }
            .foregroundStyle(isFront || isHovered ? look.high : look.dim)
            .padding(.leading, 10)
            .padding(.trailing, 12)
            .frame(height: 30)
            .background(box(9).fill(look.ink(isFront ? 0.08 : isHovered ? 0.06 : 0)))
            .overlay { if isFront { box(9).strokeBorder(look.ink(0.1)) } }
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .overlay(alignment: .trailing) {
            if isHovered { TabCross { workspace.change { $0.closeView(view: view) } }.padding(.trailing, 5) }
        }
        .onHover { isHovered = $0 }
        .onDisappear { isHovered = false }
    }
}

/// Closes a tab. It lies over the end of the tab's name.
private struct TabCross: View {
    let close: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let card = look.theme.color.surface.card
        Press("Close tab", radius: 5, hint: "Close tab", action: close) { isHovered in
            Icon(.x, 12)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 18, height: 18)
                .background {
                    ZStack {
                        box(5).fill(card)
                        box(5).fill(look.high.opacity(isHovered ? 0.2 : 0.106))
                    }
                    .shadow(color: card, radius: 4, x: -6)
                }
        }
    }
}

/// A button with words (`.sd-btn`), 26 points high.
struct PaneButton: View {
    let name: String
    var says: String?
    var isPrimary = false
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 7, action: action) { isHovered in
            Line(says ?? name, 12.5, .medium)
                .foregroundStyle(isPrimary ? look.theme.color.surface.card : look.high)
                .padding(.horizontal, 10)
                .frame(height: 26)
                .background(box(7).fill(isPrimary ? look.high : look.ink(isHovered ? 0.13 : 0.08)))
        }
        .fixedSize()
    }
}

/// A square button of a head, 28 points high.
struct WorkspaceButton: View {
    let name: String
    let icon: Glyph
    let size: CGFloat
    var isOn = false
    /// It is narrower than it is high.
    var width: CGFloat = 28
    var corners = RectangleCornerRadii(topLeading: 7, bottomLeading: 7, bottomTrailing: 7, topTrailing: 7)
    /// What its icon has at rest, where that isn't the usual.
    var rest: Color?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 7, hint: name, action: action) { isHovered in
            let isLit = isHovered || isOn
            Icon(icon, size, stroke: size < 15 ? 2 : 1.75)
                .foregroundStyle(isLit ? look.high : rest ?? look.dim)
                .frame(width: width, height: 28)
                .background(UnevenRoundedRectangle(cornerRadii: corners).fill(look.ink(isLit ? 0.07 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
        }
    }
}

/// Shows what is open beside the chat, and the menu of what can be. Once that
/// shows, it has them itself.
struct WorkspaceButtons: View {
    let app: AppModel

    @State private var place = CGRect.zero
    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            WorkspaceButton(
                name: "Show panel", icon: .panelRight, size: 16,
                corners: .init(topLeading: 7, bottomLeading: 7, bottomTrailing: 3, topTrailing: 3)
            ) { app.workspace.change { $0.toggle() } }
            WorkspaceButton(
                name: "Open panel section", icon: .chevronDown, size: 13, width: 16,
                corners: .init(topLeading: 3, bottomLeading: 3, bottomTrailing: 7, topTrailing: 7),
                rest: isHovered ? look.dim : look.ghost
            ) { app.turnViews(by: place, below: 6) }
        }
        .onHover { isHovered = $0 }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

/// A view's place without anything in it.
struct EmptyPane<Under: View>: View {
    let icon: Glyph
    let title: String
    let text: String
    /// What its text has, where that isn't the usual.
    var tone: Color?
    /// What is under the text.
    @ViewBuilder let under: Under

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 6) {
            Icon(icon, 18)
                .foregroundStyle(look.dim)
                .frame(width: 40, height: 40)
                .background(box(12).fill(look.ink(0.06)))
                .padding(.bottom, 6)
            Line(title, 13.5, .medium).foregroundStyle(look.high)
            Text(text)
                .font(.geist(12.5))
                .lineSpacing(3)
                .multilineTextAlignment(.center)
                .foregroundStyle(tone ?? look.dim)
                .frame(maxWidth: 260)
            under
        }
        .padding(.horizontal, 24)
        .padding(.vertical, 40)
        .frame(maxWidth: .infinity, minHeight: 160, maxHeight: .infinity)
    }
}

extension EmptyPane where Under == EmptyView {
    init(icon: Glyph, title: String, text: String) {
        self.init(icon: icon, title: title, text: text) {}
    }
}

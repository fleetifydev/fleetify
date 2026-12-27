import FleetifyCore
import SwiftUI

/// The menu that is open, where it belongs in the window.
struct OpenMenu: View {
    let model: AppModel
    let menu: Menu
    let window: CGSize

    private static let coming = Motion.Easing.settle.animation(0.14)
    private static let width: CGFloat = 240

    @Environment(\.look) private var look

    var body: some View {
        switch menu {
        case .session(let session, let point):
            // Near the window's bottom it opens upwards.
            let opensUp = point.y + 330 > window.height - 12
            let top = max(8, opensUp ? point.y - 330 : point.y)
            context(at: CGPoint(x: min(point.x, window.width - 248), y: top)) {
                SessionMenu(model: model, session: session)
            }
        case .draft(let point):
            context(at: CGPoint(x: min(point.x, window.width - 248), y: point.y)) { DraftMenu(model: model) }
        case .list(let point):
            let left = max(8, min(point.x, window.width - 250))
            let top = max(8, min(point.y, window.height - 290))
            context(at: CGPoint(x: left, y: top)) { ListMenu(model: model) }
        case .selection(let text, let point):
            let size = SelectionMenu.size
            SelectionMenu(model: model, text: text)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .offset(
                    x: min(point.x, window.width - size.width - 8),
                    y: min(point.y, window.height - size.height - 8)
                )
        case .account:
            let row = model.accountRow
            AccountMenu(model: model)
                .frame(width: row.width)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .comesIn(Self.coming, from: CGSize(width: 0, height: 3), scale: 0.985, anchor: .bottomLeading)
                .padding(.leading, row.minX)
                .padding(.bottom, window.height - row.minY + 6)
                .frame(width: window.width, height: window.height, alignment: .bottomLeading)
        case .device(let which, let button): device(which, by: button)
        case .choices(let open, let field): choices(open, by: field)
        case .models(_, let card): models(under: card)
        case .server(let id, let button): server(id, by: button)
        case .serverOf(let id, let button): serverOf(id, by: button)
        case .terminal(let button):
            let left = button.maxX - TerminalMenu.width
            context(at: CGPoint(x: left, y: button.maxY + 4), width: TerminalMenu.width) { TerminalMenu(app: model) }
        case .changes(let which, let button):
            let left = max(button.maxX - ChangesMenu.width, 8)
            context(at: CGPoint(x: left, y: button.maxY + 4), width: ChangesMenu.width) {
                ChangesMenu(app: model, which: which)
            }
        case .details(let rows, let button):
            let left = max(button.maxX - DetailMenu.width, 8)
            // Where there is no room for it, it goes over the button.
            let high = DetailMenu.height(of: rows.count)
            let hasRoom = button.maxY + 4 + high <= window.height
            let top = hasRoom ? button.maxY + 4 : button.minY - 4 - high
            context(at: CGPoint(x: left, y: top), width: DetailMenu.width) {
                DetailMenu(app: model, rows: rows)
            }
        case .files(let button):
            let left = max(button.maxX - FilesMenu.width, 8)
            context(at: CGPoint(x: left, y: button.maxY + 6), width: FilesMenu.width) { FilesMenu(app: model) }
        case .treeRow(let row, let point):
            let left = min(point.x, window.width - TreeMenu.width - 8)
            context(at: CGPoint(x: left, y: min(point.y, window.height - 40)), width: TreeMenu.width) {
                TreeMenu(app: model, row: row)
            }
        case .browser(let which, _, let bar):
            let width = BrowserMenu.width(of: which, model.workspace.browser)
            let right: CGFloat = switch which { case .picks: 70; case .servers: 40; case .history, .more: 6 }
            let left = which == .history ? bar.minX + 90 : bar.maxX - right - width
            context(at: CGPoint(x: max(left, 8), y: bar.minY + 40), width: width) {
                BrowserMenu(app: model, which: which)
            }
        case .views(let button, let below):
            let left = button.maxX - ViewsMenu.width
            context(at: CGPoint(x: left, y: button.maxY + below), width: ViewsMenu.width) { ViewsMenu(app: model) }
        case .tool(let name, let button): tool(name, by: button)
        case .card(let id, .at(let point)): card(id, at: point)
        case .card(let id, .over(let button)): card(id, over: button)
        case .agent(let id, let button): agent(id, by: button)
        case .item(let row, let button): item(row, by: button)
        case .agents(let field): agents(by: field)
        case .routine(let id, let button): routine(id, by: button)
        case .routineModes(let button): routineModes(by: button)
        case .routineModels(let button): routineModels(over: button)
        }
    }

    private func device(_ which: AccountModel.Which, by button: CGRect) -> some View {
        let menu = DeviceMenu(app: model, which: which)
        return menu
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .offset(x: button.maxX - DeviceMenu.width, y: min(button.maxY + 4, window.height - menu.height - 8))
    }

    private func agent(_ id: String, by button: CGRect) -> some View {
        FleetAgentMenu(app: model, id: id)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .offset(x: button.maxX - FleetAgentMenu.width, y: button.maxY + 4)
    }

    private func serverOf(_ id: String, by button: CGRect) -> some View {
        ServerChipMenu(app: model, id: id)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .offset(x: button.maxX - ServerChipMenu.width, y: button.maxY + 6)
    }

    private func server(_ id: String, by button: CGRect) -> some View {
        let size = ServerMenu.size
        return ServerMenu(app: model, id: id)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .offset(x: button.maxX - size.width, y: min(button.maxY + 4, window.height - size.height - 8))
    }

    /// Under its button, or over it where there is room only there.
    @ViewBuilder
    private func tool(_ name: String, by button: CGRect) -> some View {
        if let tools = model.tools {
            let menu = ToolMenu(app: model, tools: tools, name: name)
            let needs = menu.height + 4
            let opensUp = window.height - button.maxY < needs && button.minY >= needs
            menu
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .offset(x: button.maxX - ToolMenu.width, y: opensUp ? button.minY - needs : button.maxY + 4)
        }
    }

    /// The same with an item of the library.
    @ViewBuilder
    private func item(_ row: LibraryRow, by button: CGRect) -> some View {
        if let library = model.library {
            let menu = LibraryMenu(app: model, library: library, row: row)
            let needs = menu.height + 4
            let opensUp = window.height - button.maxY < needs && button.minY >= needs
            menu
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .offset(x: button.maxX - LibraryMenu.width, y: opensUp ? button.minY - needs : button.maxY + 4)
        }
    }

    @ViewBuilder
    private func routine(_ id: String, by button: CGRect) -> some View {
        if let routines = model.routines {
            let needs = RoutineMenu.height + 4
            let opensUp = window.height - button.maxY < needs && button.minY >= needs
            RoutineMenu(app: model, routines: routines, id: id)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .offset(x: button.maxX - RoutineMenu.width, y: opensUp ? button.minY - needs : button.maxY + 4)
        }
    }

    /// Over its button, or under it where there is more room.
    @ViewBuilder
    private func routineModes(by button: CGRect) -> some View {
        if let form = model.routines?.form {
            let isOver = button.minY >= 220 || button.minY >= window.height - button.maxY
            RoutineModeMenu(app: model, form: form, isOver: isOver)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .padding(.trailing, window.width - button.maxX)
                .padding(isOver ? .bottom : .top, isOver ? window.height - button.minY + 6 : button.maxY + 6)
                .frame(width: window.width, height: window.height, alignment: isOver ? .bottomTrailing : .topTrailing)
        }
    }

    @ViewBuilder
    private func routineModels(over button: CGRect) -> some View {
        if let form = model.routines?.form {
            ModelPicker(picking: form.picking, down: -14)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
                .padding(.leading, button.minX)
                .padding(.bottom, window.height - button.minY + 6)
                .frame(width: window.width, height: window.height, alignment: .bottomLeading)
        }
    }

    /// Under its field, or over it where there is more room.
    @ViewBuilder
    private func agents(by field: CGRect) -> some View {
        if let library = model.library, let form = library.form {
            let (above, under) = (field.minY - 14, window.height - field.maxY - 14)
            let opensUp = under < AgentPicks.most && above > under
            AgentPicks(
                app: model, library: library, form: form, width: field.width, room: opensUp ? above : under
            )
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .padding(.leading, field.minX)
            .padding(opensUp ? .bottom : .top, opensUp ? window.height - field.minY + 6 : field.maxY + 6)
            .frame(width: window.width, height: window.height, alignment: opensUp ? .bottomLeading : .topLeading)
        }
    }

    /// Where the pointer is, as far as the map has room for it there.
    @ViewBuilder
    private func card(_ id: String, at point: CGPoint) -> some View {
        if let map = model.fleetMap {
            let (place, room) = (map.place, FleetCardMenu.room)
            FleetCardMenu(app: model, map: map, id: id)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .offset(
                    x: min(point.x, max(place.minX, place.maxX - room.width)),
                    y: min(point.y, max(place.minY, place.maxY - room.height))
                )
        }
    }

    @ViewBuilder
    private func card(_ id: String, over button: CGRect) -> some View {
        if let map = model.fleetMap {
            FleetCardMenu(app: model, map: map, id: id, comesFrom: .bottomTrailing)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .frame(width: button.maxX, height: button.minY - 6, alignment: .bottomTrailing)
        }
    }

    /// Under its field, or over it where there is no room under it.
    private func choices(_ open: OpenChoices, by field: CGRect) -> some View {
        let under = window.height - field.maxY
        let opensUp = under < ChoiceList.most && field.minY > under
        let room = (opensUp ? field.minY : under) - 8
        return ChoiceList(app: model, open: open, field: field, room: room)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .padding(.leading, field.minX)
            .padding(opensUp ? .bottom : .top, opensUp ? window.height - field.minY + 2 : field.maxY + 2)
            .frame(width: window.width, height: window.height, alignment: opensUp ? .bottomLeading : .topLeading)
    }

    /// At the right end of the card with its button, under it.
    @ViewBuilder
    private func models(under card: CGRect) -> some View {
        if case .providers(let providers) = model.settings?.page {
            ModelPicker(picking: providers.standard)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                    model.menuFrame = $0
                }
                .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
                .padding(.trailing, window.width - card.maxX)
                .padding(.top, card.maxY + 6)
                .frame(width: window.width, height: window.height, alignment: .topTrailing)
        }
    }

    private func context(
        at point: CGPoint, width: CGFloat = Self.width, @ViewBuilder _ content: () -> some View
    ) -> some View {
        content()
            .padding(5)
            .frame(width: width)
            .float(look)
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.menuFrame = $0
            }
            .comesIn(Self.coming, from: CGSize(width: 0, height: 3), scale: 0.985, anchor: .topLeading)
            .offset(x: point.x, y: point.y)
    }
}

// MARK: One session

/// What can be done with one session (`session-context-menu.tsx`).
private struct SessionMenu: View {
    let model: AppModel
    let session: SessionMenuOf

    /// The editors on this Mac, once known.
    @State private var editors: [Editor]?
    @Environment(\.look) private var look

    var body: some View {
        // Read again when the list changes: a turn may end meanwhile.
        let _ = model.list.entries
        let facts = model.sessions.facts(sessionId: session.id)
        MenuPageView {
            switch model.menuPage {
            case .openIn: openIn
            case .export: export
            default:
                if case .panel = session.place { short(facts) } else { main(facts) }
            }
        }
        .id(model.menuPage)
    }

    private func row(_ name: String, _ action: SessionAction, ends: [MenuRow.End] = [], isDanger: Bool = false)
        -> MenuRow
    {
        MenuRow(name, ends: ends, isDanger: isDanger) { model.act(action, on: session) }
    }

    /// In Fleet's panel.
    @ViewBuilder
    private func short(_ facts: SessionFacts?) -> some View {
        row("Open chat", .openChat)
        if facts?.folder != nil { MenuRow("Open in", ends: [.more]) { model.menuPage = .openIn } }
        MenuLine()
        if session.canRename { row("Rename", .rename, ends: [.key("R")]) }
        MenuRow("Export", ends: [.more]) { model.menuPage = .export }
        if facts?.isRunning == true {
            MenuLine()
            row("Stop agent", .stop, ends: [.key("S")])
        }
        MenuLine()
        row("Delete", .delete, ends: [.key("D")], isDanger: true)
    }

    @ViewBuilder
    private func main(_ facts: SessionFacts?) -> some View {
        if facts?.folder != nil {
            MenuRow("Open in", ends: [.more]) { model.menuPage = .openIn }
            MenuLine()
        }
        row(session.pinned ? "Unpin" : "Pin", .pin, ends: [.key("P")])
        row("Rename", .rename, ends: [.key("R")])
        row("Fork", .fork, ends: [.key("F")])
        if session.nest > 0 {
            let name = session.nestFolded ? "Show nested sessions" : "Hide nested sessions"
            row(name, .foldNest, ends: [.note(String(session.nest))])
        }
        MenuRow("Export", ends: [.more]) { model.menuPage = .export }
        if session.isInChat { row("Send feedback", .sendFeedback) }
        MenuLine()
        if session.isInChat, let chat = model.chat, chat.session == session.id, chat.status.canClear {
            row("Clear chat", .clear)
        }
        if facts?.isActive == true { row("Stop agent", .stop, ends: [.key("S")]) }
        row("Restart agent", .restart)
        row("Reset session", .reset)
        MenuLine()
        row("Archive", .archive, ends: [.key("A")])
        row("Delete", .delete, ends: [.key("D")], isDanger: true)
    }

    @ViewBuilder private var openIn: some View {
        MenuRow.back("Open in") { model.menuPage = .main }
        MenuLine()
        row("Finder", .showFolder)
        if let editors {
            ForEach(editors, id: \.id) { editor in
                row(editor.name, .openIn(editor: editor.id))
            }
        } else {
            Words("Looking for editors…", 12.5)
                .foregroundStyle(look.dim)
                .frame(height: 12.5 * Typography.Body.leading)
                .padding(.vertical, 6)
                .padding(.horizontal, 10)
                .task { editors = await model.core.editors() }
        }
    }

    @ViewBuilder private var export: some View {
        MenuRow.back("Export") { model.menuPage = .main }
        MenuLine()
        row("Markdown", .export(.markdown))
        row("JSON", .export(.json))
    }
}

/// What can be done with a session that isn't started yet
/// (`SessionBreadcrumb` in `chat/session-details.tsx`).
private struct DraftMenu: View {
    let model: AppModel

    @Environment(\.look) private var look

    var body: some View {
        let folder = model.chat?.draft?.state.folder
        MenuPageView {
            if let folder {
                HStack(spacing: 7) {
                    Icon(.folderOpen, 13)
                    Line(folder.name, 12.5)
                }
                .foregroundStyle(look.dim)
                .padding(.top, 6)
                .padding(.bottom, 4)
                .padding(.horizontal, 10)
                MenuLine()
            }
            run("Rename") { model.startRenaming() }
            if let folder {
                if folder.isHere { run("Show in Finder") { model.core.showFolder(folder: folder.path) } }
                run("Copy path") { copyToPasteboard(folder.path) }
            }
        }
    }

    private func run(_ name: String, _ action: @escaping @MainActor () -> Void) -> MenuRow {
        MenuRow(name) {
            model.closeMenu()
            action()
        }
    }
}

// MARK: The list

/// How the list is set up, and what is done to all of it.
private struct ListMenu: View {
    let model: AppModel

    private static let groups: [(GroupBy, String)] = [(.project, "Project"), (.status, "Status"), (.none, "None")]
    private static let sorts: [(SortBy, String)] = [(.recent, "Recent"), (.status, "Status"), (.name, "Name")]

    private var options: SessionListOptions { model.list.options }

    var body: some View {
        MenuPageView {
            switch model.menuPage {
            case .groupBy:
                choices("Group by", Self.groups, options.groupBy) { model.sessions.groupBy(groupBy: $0) }
            case .sortBy:
                choices("Sort by", Self.sorts, options.sortBy) { model.sessions.sortBy(sortBy: $0) }
            default: main
            }
        }
        .id(model.menuPage)
    }

    private func run(_ name: String, isDanger: Bool = false, _ action: @escaping @MainActor () -> Void) -> MenuRow {
        MenuRow(name, isDanger: isDanger) {
            model.closeMenu()
            action()
        }
    }

    @ViewBuilder private var main: some View {
        let count = model.list.listed.count
        run("New session") { model.newSession() }
        MenuLine()
        MenuRow("Group by", ends: [.note(name(of: options.groupBy, in: Self.groups)), .more]) {
            model.menuPage = .groupBy
        }
        MenuRow("Sort by", ends: [.note(name(of: options.sortBy, in: Self.sorts)), .more]) {
            model.menuPage = .sortBy
        }
        run("Collapse all") { model.sessions.foldAllGroups(folded: true) }
            .disabled(options.groupBy == .none)
        run("Expand all") { model.sessions.foldAllGroups(folded: false) }
            .disabled(!options.hasFoldedGroups)
        MenuLine()
        run("Archive all (\(count))") { model.archiveAll() }
        run("Delete all sessions (\(count))", isDanger: true) { model.deleteAll() }
    }

    private func name<Value: Equatable>(of value: Value, in names: [(Value, String)]) -> String {
        names.first { $0.0 == value }?.1 ?? ""
    }

    @ViewBuilder
    private func choices<Value: Equatable>(
        _ title: String,
        _ names: [(Value, String)],
        _ picked: Value,
        _ pick: @escaping (Value) -> Void
    ) -> some View {
        MenuRow.back(title) { model.menuPage = .main }
        MenuLine()
        ForEach(names, id: \.1) { value, name in
            MenuRow(name, ends: value == picked ? [.tick] : []) { pick(value) }
        }
    }
}

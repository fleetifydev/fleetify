import FleetifyCore
import SwiftUI

/// The files of a session's folder: the one that shows, and beside it the tree
/// (`workspace/panes/files-view.tsx`).
struct FilesPane: View {
    let app: AppModel
    let files: FilesModel

    @State private var width: CGFloat = 0
    /// How wide the tree was as its edge was taken.
    @State private var pulled: CGFloat?
    @State private var isOnEdge = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            FilesBar(app: app, files: files)
            if files.look?.root != nil {
                content
            } else {
                EmptyPane(icon: .folder, title: "No folder", text: "Open a session to browse its files.")
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .followsLinks(of: app)
        .task(id: ObjectIdentifier(files)) { await files.follow() }
    }

    private var content: some View {
        let tree = treeWidth(settings: files.settings, whole: Float(width), hasFile: files.file != nil)
        let isLeft = files.settings.place == .left
        let shown = CGFloat(tree.width)
        return ZStack(alignment: .trailing) {
            HStack(spacing: 0) {
                if files.settings.hasTree, isLeft {
                    FileTree(app: app, files: files, width: shown).frame(width: shown)
                    edge(shown)
                }
                VStack(spacing: 0) {
                    if let file = files.file, let why = file.saveTrouble {
                        trouble(why, isConflict: file.isConflict)
                    }
                    FileShown(app: app, files: files, isCovered: files.settings.hasTree && tree.liesOver)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
                if files.settings.hasTree, !isLeft, !tree.liesOver {
                    edge(shown)
                    FileTree(app: app, files: files, width: shown).frame(width: shown)
                }
            }
            if files.settings.hasTree, tree.liesOver {
                FileTree(app: app, files: files, width: shown)
                    .frame(width: shown)
                    .background(look.theme.color.surface.card)
                    .overlay(alignment: .leading) { look.line.frame(width: 1) }
                    .shadow(color: .black.opacity(0.4), radius: 14, x: -4)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .clipped()
    }

    /// Says that what was written couldn't be saved, and that it isn't lost.
    private func trouble(_ why: String, isConflict: Bool) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Paragraph(isConflict ? why : "Couldn't save: \(why)", 11.5).foregroundStyle(look.med)
                Paragraph(isConflict ? "Yours isn't saved yet. Which one stays?" : "Your edits are kept.", 11.5)
            }
            HStack(spacing: 8) {
                act(isConflict ? "Save mine" : "Try again") { files.save() }
                if isConflict { act("Take the new one") { files.discard() } }
            }
        }
        .foregroundStyle(look.dim)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(look.ink(0.03))
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func act(_ name: String, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 6, action: action) { _ in
            Line(name, 11.5, .medium)
                .foregroundStyle(look.med)
                .padding(.horizontal, 9)
                .padding(.vertical, 3)
                .overlay(box(6).strokeBorder(look.theme.color.border.strong, lineWidth: 1))
        }
        .fixedSize()
    }

    /// The line beside the tree, which makes it wider.
    private func edge(_ now: CGFloat) -> some View {
        let isLit = isOnEdge || pulled != nil
        return (isLit ? look.ink(0.22) : look.line)
            .frame(width: 1)
            .overlay {
                Color.clear
                    .frame(width: 9)
                    .contentShape(Rectangle())
                    .onHover { isOn in
                        isOnEdge = isOn
                        if isOn { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
                    }
                    .gesture(
                        DragGesture(minimumDistance: 0, coordinateSpace: .global)
                            .onChanged { drag in
                                let from = pulled ?? now
                                pulled = from
                                let way = drag.translation.width
                                let limits = treeWidthLimits().map { CGFloat($0) }
                                let width = from + (files.settings.place == .left ? way : -way)
                                files.pull(to: UInt16(min(max(width.rounded(), limits[0]), limits[1])))
                            }
                            .onEnded { _ in
                                pulled = nil
                                files.set(files.settings)
                            }
                    )
            }
            .zIndex(1)
    }
}

/// The file's path, and what can be done with it and the tree.
private struct FilesBar: View {
    let app: AppModel
    let files: FilesModel

    @Environment(\.look) private var look

    var body: some View {
        let hasTree = files.settings.hasTree
        HStack(spacing: 8) {
            if let file = files.file {
                crumbs(file)
                if file.isUnsaved {
                    Circle()
                        .fill(look.high.opacity(0.7))
                        .frame(width: 7, height: 7)
                        .padding(.leading, -2)
                        .help("Unsaved changes")
                        .accessibilityLabel("Unsaved changes")
                }
            }
            Spacer(minLength: 0)
            HStack(spacing: 2) {
                if files.file?.isMarkdown == true {
                    let shows = files.showsPage
                    BarButton(app: app, name: shows ? "Edit source" : "Show the page", icon: shows ? .codeXml : .eye) {
                        files.turnPage()
                    }
                }
                BarButton(app: app, name: "Collapse all folders", icon: .foldVertical) { files.foldAll() }
                    .disabled(files.look?.isAnyOpen != true || !hasTree)
                BarButton(app: app, name: hasTree ? "Hide file tree" : "Show file tree", icon: .list, isOn: hasTree) {
                    files.set(files.settings.with(hasTree: !files.settings.hasTree))
                }
                BarButton(app: app, name: "More", icon: .ellipsis, opens: true)
            }
            .fixedSize()
        }
        .padding(.leading, 14)
        .padding(.trailing, 8)
        .frame(height: 37)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }

    private func crumbs(_ file: FileLooks) -> some View {
        HStack(spacing: 0) {
            ForEach(Array(file.crumbs.enumerated()), id: \.offset) { nth, crumb in
                if nth == file.crumbs.count - 1 {
                    Line(crumb.name, 13.5, .medium)
                        .foregroundStyle(look.high)
                        .padding(.horizontal, 3)
                        .layoutPriority(1)
                } else {
                    Press(crumb.name, radius: 5, hint: "Show in the tree") {
                        if let folder = crumb.folder { files.unfold(folder) }
                    } content: { isHovered in
                        let isLit = isHovered && crumb.folder != nil
                        Line(crumb.name, 13.5)
                            .foregroundStyle(isLit ? look.high : look.dim)
                            .padding(.horizontal, 3)
                            .padding(.vertical, 2)
                            .background(box(5).fill(look.ink(isLit ? 0.06 : 0)))
                    }
                    Line("/", 13.5).foregroundStyle(look.ghost).padding(.horizontal, 1).fixedSize()
                }
            }
        }
        .help(file.path)
    }
}

private struct BarButton: View {
    let app: AppModel
    let name: String
    let icon: Glyph
    var isOn = false
    /// It opens the menu of the files.
    var opens = false
    var action: @MainActor () -> Void = {}

    @State private var place = CGRect.zero
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let isOpen = if opens, case .files = app.menu { true } else { false }
        Press(name, radius: 7, hint: name) {
            guard opens else { return action() }
            if isOpen { app.closeMenu() } else { app.open(.files(by: place)) }
        } content: { isHovered in
            let isLit = isEnabled && (isHovered || isOn || isOpen)
            Icon(icon, 15, stroke: 1.75)
                .foregroundStyle(!isEnabled ? look.ghost : isHovered ? look.high : look.med)
                .frame(width: 30, height: 28)
                .background(box(7).fill(look.ink(isLit ? 0.08 : 0)))
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

/// The file, or why none shows.
private struct FileShown: View {
    let app: AppModel
    let files: FilesModel
    /// The tree lies over a part of it.
    let isCovered: Bool

    @Environment(\.look) private var look

    var body: some View {
        if let file = files.file {
            if let why = file.trouble {
                says(nil, "Can’t show this file", why)
            } else if !file.hasText {
                LoadingLine()
            } else if files.showsPage {
                page
            } else {
                FileText(
                    files: files, colors: files.colors, stamp: files.stamp, colorStamp: files.colorStamp,
                    path: file.path, wraps: files.settings.wraps, tab: files.settings.tab, line: file.line,
                    asked: file.asked, isCovered: isCovered
                ) { [weak app] in app?.addToChat($0, of: files) }
                .onChange(of: Wants(path: file.path, version: file.version, isDark: look.isDark), initial: true) {
                    files.paint(isDark: look.isDark)
                }
            }
        } else {
            says(
                .folder, "Open files appear here",
                "Pick a file in the tree, or click a file path in the conversation."
            )
        }
    }

    /// What other colours are needed for.
    private struct Wants: Equatable {
        let path: String
        let version: Int
        let isDark: Bool
    }

    private var page: some View {
        GeometryReader { page in
            ScrollView {
                Whole(flows: [markdown(files.text, look, .page, isKept: false)])
                    .padding(EdgeInsets(top: 20, leading: 24, bottom: 36, trailing: 24))
                    .frame(maxWidth: .infinity, minHeight: page.size.height, alignment: .topLeading)
                    .background(SelectionArea(texts: files.texts, scroll: files.page))
                    .coordinateSpace(.named(PageScroll.space))
            }
            .scrollIndicators(.never)
        }
        .overlay(alignment: .topTrailing) { PageThumb(place: files.page.place) }
        .environment(\.pageTexts, files.texts)
    }

    private func says(_ icon: Glyph?, _ title: String, _ text: String) -> some View {
        VStack(spacing: 6) {
            if let icon { Icon(icon, 22, stroke: 1.5).foregroundStyle(look.dim).padding(.bottom, 6) }
            Line(title, 14, .medium).foregroundStyle(look.high)
            Text(verbatim: text)
                .font(.geist(13))
                .lineSpacing(3)
                .multilineTextAlignment(.center)
                .foregroundStyle(look.dim)
                .frame(maxWidth: 280)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// A thin bar that runs along the top while a file is read.
private struct LoadingLine: View {
    @State private var isAtEnd = false
    @Environment(\.look) private var look

    var body: some View {
        GeometryReader { room in
            look.ink(0.3)
                .frame(width: room.size.width * 0.3, height: 2)
                .offset(x: room.size.width * (isAtEnd ? 1.14 : -0.3))
                .animation(Motion.Easing.easeInOut.animation(1).repeatForever(autoreverses: false), value: isAtEnd)
        }
        .clipped()
        .onAppear { isAtEnd = true }
    }
}

/// What can be done with the files as a whole.
struct FilesMenu: View {
    static let width: CGFloat = 250

    let app: AppModel

    var body: some View {
        if let files = app.workspace.files, let look = files.look {
            switch app.menuPage {
            case .treePlace: places(files)
            case .tabs: tabs(files)
            case .moreFiles: more(files, look)
            default: main(files, look)
            }
        }
    }

    private func main(_ files: FilesModel, _ look: FilesLook) -> some View {
        let settings = files.settings
        return MenuPageView {
            row("Go to file or search", ends: [.key("⌘P")]) { files.goToFilter() }
            if let root = look.root {
                row("New file…") { app.askToCreate(in: root, isFolder: false, files) }
                row("New folder…") { app.askToCreate(in: root, isFolder: true, files) }
            }
            MenuLine()
            row("Show file tree", ends: tick(settings.hasTree)) { files.set(files.settings.with(hasTree: !files.settings.hasTree)) }
            MenuRow("File tree position", ends: [.note(name(of: settings.place)), .more]) { app.menuPage = .treePlace }
            MenuLine()
            row("Collapse all folders") { files.foldAll() }.disabled(!look.isAnyOpen)
            MenuLine()
            row("Word wrap", ends: tick(settings.wraps)) { files.set(settings.with(wraps: !settings.wraps)) }
            row("Auto save", ends: tick(settings.savesItself)) { files.turnSaving() }
            MenuRow("Tab size", ends: [.note("\(settings.tab)"), .more]) { app.menuPage = .tabs }
            MenuRow("More settings", ends: [.more]) { app.menuPage = .moreFiles }
        }
    }

    private func places(_ files: FilesModel) -> some View {
        MenuPageView {
            MenuRow.back("File tree position") { app.menuPage = .main }
            ForEach([TreePlace.auto, .left, .right], id: \.self) { place in
                row(name(of: place), ends: tick(files.settings.place == place)) {
                    files.set(files.settings.with(hasTree: true, place: place))
                }
            }
        }
    }

    private func tabs(_ files: FilesModel) -> some View {
        MenuPageView {
            MenuRow.back("Tab size") { app.menuPage = .main }
            ForEach([UInt8(2), 4, 8], id: \.self) { tab in
                row("\(tab) spaces", ends: tick(files.settings.tab == tab)) { files.set(files.settings.with(tab: tab)) }
            }
        }
    }

    private func more(_ files: FilesModel, _ look: FilesLook) -> some View {
        let file = look.file
        return MenuPageView {
            MenuRow.back("More settings") { app.menuPage = .main }
            row("Save now", ends: [.key("⌘S")]) { files.save() }.disabled(file?.isUnsaved != true)
            row("Find in file", ends: [.key("⌘F")]) { files.find() }.disabled(!files.canFind)
            MenuLine()
            Group {
                row("Copy path") { copyToPasteboard(file?.path ?? "") }
                row("Copy relative path") { copyToPasteboard(file?.relative ?? "") }
            }
            .disabled(file == nil)
            row("Show in Finder") { app.core.showFolder(folder: file?.path ?? look.root ?? "") }
                .disabled(look.isRemote || look.root == nil)
            MenuLine()
            row("Close file") { files.closeFile() }.disabled(file == nil)
        }
    }

    private func name(of place: TreePlace) -> String {
        switch place {
        case .auto: "Automatic"
        case .left: "Left"
        case .right: "Right"
        }
    }

    private func tick(_ isOn: Bool) -> [MenuRow.End] { isOn ? [.tick] : [] }

    private func row(
        _ name: String, ends: [MenuRow.End] = [], _ action: @escaping @MainActor () -> Void
    ) -> MenuRow {
        MenuRow(name, ends: ends) {
            app.closeMenu()
            action()
        }
    }
}

/// What can be done with a row of the tree, or with the folder itself.
struct TreeMenu: View {
    static let width: CGFloat = 220

    let app: AppModel
    let row: TreeRow?

    var body: some View {
        if let files = app.workspace.files, let look = files.look, let root = look.root {
            let path = row?.path ?? root
            let isFolder = row?.kind != .file
            MenuPageView {
                if let row {
                    act(isFolder ? (row.kind == .folder(isOpen: true) ? "Collapse" : "Expand") : "Open") {
                        if isFolder { files.turn(path) } else { files.open(path) }
                    }
                    MenuLine()
                }
                if isFolder {
                    act("New file…") { app.askToCreate(in: path, isFolder: false, files) }
                    act("New folder…") { app.askToCreate(in: path, isFolder: true, files) }
                }
                if let row {
                    act("Rename…") { app.askToRename(row, files) }
                    act("Delete…") { app.askToDelete(row, files) }
                }
                MenuLine()
                act("Copy path") { copyToPasteboard(path) }
                if let row { act("Copy relative path") { copyToPasteboard(row.relative) } }
                if !look.isRemote { act("Show in Finder") { app.core.showFolder(folder: path) } }
            }
        }
    }

    private func act(_ name: String, _ action: @escaping @MainActor () -> Void) -> MenuRow {
        MenuRow(name) {
            app.closeMenu()
            action()
        }
    }
}

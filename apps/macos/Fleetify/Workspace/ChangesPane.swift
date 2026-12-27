import FleetifyCore
import SwiftUI

/// What a session's folder has changed (`workspace/panes/diff-view.tsx`).
struct ChangesPane: View {
    let app: AppModel
    let chat: ChatModel
    @Bindable var changes: ChangesModel

    @FocusState private var isInField: Bool
    @Environment(\.look) private var look

    private var isRunning: Bool { chat.status.running }

    var body: some View {
        Group {
            if let shown = changes.look, shown.hasFolder {
                VStack(spacing: 0) {
                    ChangesBar(app: app, changes: changes, shown: shown)
                    Fold(isOpen: changes.isSearching) { find }
                    page(shown).frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else {
                EmptyPane(
                    icon: .gitBranch, title: "No active project", text: "Open a session to see what it changed."
                )
            }
        }
        .environment(\.pageTexts, changes.texts)
        // Something may have changed them while they didn't show.
        .onAppear { changes.comeBack() }
        .onChange(of: isRunning) { if !isRunning { changes.read() } }
        .onChange(of: changes.isSearching) { isInField = changes.isSearching }
        .task(id: ObjectIdentifier(changes)) { await changes.follow() }
    }

    private var find: some View {
        let hint = "Find in changes"
        let hasQuery = !changes.query.isEmpty
        return HStack(spacing: 10) {
            HStack(spacing: 7) {
                Icon(.search, 13)
                TextField("", text: $changes.query, prompt: Text(verbatim: hint).foregroundStyle(look.dim))
                    .textFieldStyle(.plain)
                    .font(.geist(13))
                    .foregroundStyle(look.high)
                    .tint(look.high)
                    .focused($isInField)
                    .accessibilityLabel(hint)
                if hasQuery {
                    Press("Clear", radius: 4) {
                        changes.query = ""
                    } content: { _ in
                        Icon(.x, 12).padding(2)
                    }
                }
            }
            .foregroundStyle(look.dim)
            .padding(.horizontal, 9)
            .frame(height: 30)
            .background(box(8).fill(look.ink(0.06)))
            .overlay(box(8).strokeBorder(look.ink(isInField ? 0.22 : 0), lineWidth: 1).allowsHitTesting(false))
            .contentShape(box(8))
            .onTapGesture { isInField = true }
            if hasQuery { Line(changes.found.says, 12).foregroundStyle(look.dim).fixedSize() }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
        .disabled(!changes.isSearching)
    }

    @ViewBuilder
    private func page(_ shown: ChangesLook) -> some View {
        if let why = shown.trouble, !shown.isLoading {
            if why.lowercased().contains("not a git repository") {
                EmptyPane(
                    icon: .gitBranch, title: "Not a git repository",
                    text: """
                        This folder isn't tracked by git, so there's nothing to compare. Run git init in it to see \
                        changes here.
                        """
                )
            } else {
                EmptyPane(icon: .circleAlert, title: "Diff failed", text: why) {
                    PaneButton(name: "Try again") { changes.read() }.padding(.top, 8)
                }
            }
        } else if shown.files.isEmpty {
            if shown.isLoading {
                Line("Reading the changes…", 13)
                    .foregroundStyle(look.dim)
                    .padding(24)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            } else {
                EmptyPane(
                    icon: .circleCheck, title: "No changes",
                    text: shown.scope == .working
                        ? "Nothing uncommitted in this folder."
                        : "Nothing ahead of \(shown.base) and nothing uncommitted."
                )
            }
        } else if changes.files.isEmpty {
            EmptyPane(
                icon: .search, title: "No match", text: "Nothing in the changes reads “\(changes.searched)”."
            )
        } else {
            HStack(spacing: 0) {
                files(shown)
                if changes.hasList {
                    ChangesList(changes: changes)
                        .frame(width: 240)
                        .overlay(alignment: .leading) { look.line.frame(width: 1) }
                        .comesIn(Motion.Easing.arrive.animation(0.26), from: CGSize(width: 16, height: 0))
                }
            }
        }
    }

    private func files(_ shown: ChangesLook) -> some View {
        GeometryReader { page in
            ScrollView {
                ChangedFiles(app: app, changes: changes, leftOut: shown.leftOut, page: page.size)
                    .frame(minHeight: page.size.height, alignment: .top)
                    .background(SelectionArea(texts: changes.texts, scroll: changes.scroll))
                    .coordinateSpace(.named(PageScroll.space))
            }
            .scrollIndicators(.never)
            .overlay(alignment: .top) { HeadInSight(app: app, changes: changes, width: page.size.width) }
        }
        .clipped()
        .overlay(alignment: .topTrailing) { PageThumb(place: changes.scroll.place) }
        .background { StepWatch(changes: changes) }
    }
}

/// Tells the lines when others came into sight. Only this is made anew with
/// every frame that the page scrolls.
private struct StepWatch: View {
    static let height: CGFloat = 200

    let changes: ChangesModel

    var body: some View {
        let step = Int(changes.scroll.place.offset / Self.height)
        Color.clear.onChange(of: step, initial: true) { changes.step = step }
    }
}

/// The project, what is compared, and what can be done with all of it.
private struct ChangesBar: View {
    let app: AppModel
    let changes: ChangesModel
    let shown: ChangesLook

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Line(shown.project, 13.5).fixedSize()
            if let branch = shown.branch {
                if branch != shown.base {
                    Line(shown.base, 13.5).fixedSize().foregroundStyle(look.high).padding(.leading, 6)
                    Icon(.arrowRight, 13)
                }
                Line(branch, 13.5).foregroundStyle(look.high).help(branch)
            }
            ChangesButton(app: app, name: "What to compare", icon: .chevronDown, size: 14, opens: .compare, side: 22)
                .padding(.leading, -4)
            if shown.scope == .auto, let shows = shown.shows {
                Line(shows == .working ? "Uncommitted" : "Branch", 11.5)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .frame(height: 19)
                    .background(box(5).fill(look.ink(0.07)))
            }
            Spacer(minLength: 0)
            ChangesButton(app: app, name: "Search changes", icon: .search, isOn: changes.isSearching) {
                changes.turnSearch()
            }
            ChangesButton(app: app, name: "File list", icon: .list, isOn: changes.hasList) {
                changes.hasList.toggle()
            }
            ChangesButton(app: app, name: "More", icon: .ellipsis, opens: .more)
        }
        .foregroundStyle(look.dim)
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .frame(height: 43)
        .padding(.bottom, 1)
        .overlay(alignment: .bottom) { look.line.frame(height: 1) }
    }
}

/// A square button of the view, which does something or opens a menu.
private struct ChangesButton: View {
    let app: AppModel
    let name: String
    let icon: Glyph
    var size: CGFloat = 15
    var isOn = false
    var color: Color?
    var opens: ChangesMenu.Which?
    var side: CGFloat = 26
    var action: @MainActor () -> Void = {}

    @State private var place = CGRect.zero
    @Environment(\.look) private var look

    private var isOpen: Bool {
        guard case .changes(let which, _) = app.menu else { return false }
        return which == opens
    }

    var body: some View {
        Press(name, radius: 7, hint: name) {
            guard let opens else { return action() }
            if isOpen { app.closeMenu() } else { app.open(.changes(opens, by: place)) }
        } content: { isHovered in
            let isLit = isHovered || isOn || isOpen
            Icon(icon, size)
                .foregroundStyle(isHovered || color == nil ? (isLit ? look.high : look.dim) : color ?? look.dim)
                .frame(width: side, height: side)
                .background(box(7).fill(look.ink(isLit ? 0.08 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

/// The files with their lines. Only those near what is in sight are there.
private struct ChangedFiles: View {
    let app: AppModel
    let changes: ChangesModel
    let leftOut: String?
    let page: CGSize

    @Environment(\.look) private var look

    var body: some View {
        let (places, height) = changes.places()
        let start = (CGFloat(changes.step) - 1) * StepWatch.height
        let end = start + page.height + 3 * StepWatch.height
        ZStack(alignment: .topLeading) {
            ForEach(places.filter { $0.end >= start && $0.top <= end }, id: \.file.path) { place in
                VStack(spacing: 0) {
                    FileHead(app: app, changes: changes, file: place.file, width: page.width)
                    if place.height > 0 {
                        FileLines(
                            changes: changes, place: place, width: page.width,
                            start: start - place.top - ChangePlace.head, end: end - place.top - ChangePlace.head
                        )
                    }
                    look.line.frame(height: 1)
                }
                .frame(width: page.width)
                .offset(y: place.top)
            }
            if let leftOut {
                Line(leftOut, 13).foregroundStyle(look.dim).padding(24).offset(y: height)
            }
        }
        .frame(width: page.width, height: height + (leftOut == nil ? 0 : 68), alignment: .topLeading)
    }
}

/// The head of the file that the page is scrolled into: it stays until the next
/// one comes.
private struct HeadInSight: View {
    let app: AppModel
    let changes: ChangesModel
    let width: CGFloat

    var body: some View {
        let above = changes.scroll.place.offset
        let place = changes.places().all.last { $0.top <= above }
        if let place, above > place.top + 0.5, above < place.end - 1 {
            FileHead(app: app, changes: changes, file: place.file, width: width)
                .offset(y: min(place.end - above - ChangePlace.head, 0))
        }
    }
}

extension FileLook {
    fileprivate var icon: Glyph {
        switch self {
        case .note: .stickyNote
        case .page: .globe
        case .picture: .picture
        case .code: .codeXml
        case .settings: .file
        case .text: .fileText
        }
    }
}

extension Look {
    /// The colours of what is new, and of what is gone.
    fileprivate var added: Color { rgb(isDark ? 0x3fb950 : 0x1a7f37) }
    fileprivate var removed: Color { rgb(isDark ? 0xe5735f : 0xcf222e) }
}

private struct FileCounts: View {
    let file: ChangeFile
    let gap: CGFloat
    let font: Font

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: gap) {
            if let added = file.added { Text(verbatim: added).foregroundStyle(look.added) }
            if let removed = file.removed { Text(verbatim: removed).foregroundStyle(look.removed) }
        }
        .font(font)
        .monospacedDigit()
        .fixedSize()
    }
}

private struct FileHead: View {
    let app: AppModel
    let changes: ChangesModel
    let file: ChangeFile
    let width: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let isViewed = changes.viewed.contains(file.path)
        let isThere = file.status != .deleted
        // The buttons aren't in the one that folds the file, but all of it is
        // one row: what has no room goes out at its end.
        ZStack(alignment: .leading) {
            Press(file.path, radius: 0) {
                changes.turn(file)
            } content: { isHovered in
                look.theme.color.text.primary.opacity(isHovered ? 0.06 : 0.04)
                    .background(look.theme.color.surface.card)
            }
            .accessibilityValue(changes.folded.contains(file.path) ? "Collapsed" : "Expanded")
            HStack(spacing: 8) {
                title(isViewed: isViewed).allowsHitTesting(false).accessibilityHidden(true)
                ChangesButton(
                    app: app, name: isViewed ? "Viewed" : "Mark as viewed", icon: isViewed ? .circleCheck : .circle,
                    color: isViewed ? look.added : nil
                ) { changes.mark(file, isViewed: !isViewed) }
                if isThere {
                    ChangesButton(app: app, name: "Open file", icon: .arrowUpRight) { app.openFile(changes.wholePath(file)) }
                }
                ChangesButton(app: app, name: "File", icon: .ellipsis, opens: .file(file.path))
            }
            .padding(.trailing, 6)
        }
        .frame(width: width, height: ChangePlace.head, alignment: .leading)
        .clipped()
        .contentShape(Rectangle())
    }

    private func title(isViewed: Bool) -> some View {
        HStack(spacing: 8) {
            Turning(isOpen: !changes.folded.contains(file.path), 14, Motion.Easing.settle.animation(0.18))
            Icon(file.look.icon, 14).opacity(isViewed ? 0.55 : 1)
            RichText(content: name)
                .environment(\.pageTexts, nil)
                .allowsHitTesting(false)
                .modifier(AsWideAs(most: (width - 18) * 0.6))
                .fixedSize(horizontal: true, vertical: false)
                .clipped()
                .opacity(isViewed ? 0.55 : 1)
            if !file.folder.isEmpty { Line(file.folder, 12.5) }
            Spacer(minLength: 0)
            FileCounts(file: file, gap: 6, font: .code(12.5)).padding(.trailing, 4)
        }
        .foregroundStyle(look.dim)
        .padding(.leading, 12)
    }

    private var name: RichContent {
        let color =
            switch file.status {
            case .added: look.added
            case .deleted: look.removed
            case .renamed, .modified: look.high
            }
        var style = TextLook(color: color)
        style.isStruck = file.status == .deleted
        return RichContent(
            runs: markedRuns(file.name, changes.searched, style), size: 13.5, leading: 1.5, wrap: .never
        )
    }
}

/// `text` with what is searched for marked in it.
@MainActor
private func markedRuns(_ text: String, _ query: String, _ style: TextLook) -> [TextRun] {
    guard !query.isEmpty else { return [TextRun(text: text, look: style)] }
    var mark = style
    mark.frame = TextFrame(fill: rgb(0xd29922, 0.4), line: nil, radius: 2, beside: 0)
    return searchedParts(text: text, query: query).map { TextRun(text: $0.text, look: $0.isFound ? mark : style) }
}

/// The lines of a file, which scroll sideways together. `start` and `end` are
/// between which of them there are any.
private struct FileLines: View {
    let changes: ChangesModel
    let place: ChangePlace
    let width: CGFloat
    let start: CGFloat
    let end: CGFloat

    @Environment(\.look) private var look

    /// What another colouring is needed for.
    private struct Wants: Equatable {
        let version: Int?
        let lines: Int
        let isDark: Bool
        let isSearching: Bool
    }

    var body: some View {
        let body = place.body
        let whole = max(body.width, width)
        let paint = changes.paints[place.file.path]
        let wants = Wants(
            version: changes.look?.version, lines: changes.linesVersion, isDark: look.isDark,
            isSearching: !changes.searched.isEmpty
        )
        let rows = ZStack(alignment: .topLeading) {
            ForEach(inSight, id: \.self) { nth in
                row(nth, body.rows[nth].row, paint)
                    .frame(width: whole, alignment: .leading)
                    .offset(y: body.rows[nth].top)
            }
        }
        .frame(width: whole, height: body.height, alignment: .topLeading)
        // A press beside a line selects too.
        .background { PressArea() }
        Group {
            // One that has nowhere to go would keep the wheel from the page.
            if whole > width {
                ScrollView(.horizontal) { rows }.scrollIndicators(.never)
            } else {
                rows
            }
        }
        .frame(width: width, height: place.height, alignment: .top)
        .clipped()
        .opacity(min(place.height / body.height, 1))
        .onChange(of: wants, initial: true) {
            if !wants.isSearching { changes.paint(place.file.path, isDark: wants.isDark) }
        }
    }

    private var inSight: [Int] {
        let rows = place.body.rows
        return rows.indices.filter { rows[$0].top + 42 >= start && rows[$0].top <= end }
    }

    @ViewBuilder
    private func row(_ nth: Int, _ row: ChangeRow, _ paint: ChangePaint?) -> some View {
        switch row {
        case .note(let says):
            Line(says, 12.5).foregroundStyle(look.dim).padding(.horizontal, 16).frame(height: 40)
        case .gap(let hunk, let says, let context):
            WideButton(name: "Show these lines", icon: .chevronUp, width: width) {
                Line(says, 13).fixedSize()
                if !context.isEmpty {
                    Text(verbatim: context).font(.code(12.5)).lineLimit(1).foregroundStyle(look.med)
                }
            } action: {
                changes.showMore(of: place.file, before: hunk)
            }
            .help("Show these lines")
            .padding(.vertical, 4)
        case .more:
            WideButton(name: "Show more lines", icon: .chevronDown, width: width) {
                Line("Show more lines", 13)
            } action: {
                changes.showMore(of: place.file)
            }
            .padding(.top, 6)
        case .line(let line):
            LineOfCode(line: line, runs: runs(of: line, paint))
                .environment(\.textPath, TextPath(part: place.file.path, places: [nth]))
        }
    }

    private func runs(of line: ChangeLine, _ paint: ChangePaint?) -> [TextRun] {
        let plain = TextLook(color: look.high, isCode: true)
        guard changes.searched.isEmpty else { return markedRuns(line.text, changes.searched, plain) }
        let side: [[CodeRun]]? =
            switch line.side {
            case .after: paint?.after
            case .before: paint?.before
            case .whole: paint?.whole
            }
        guard let side, line.nth < side.count else { return [TextRun(text: line.text, look: plain)] }
        return codeRuns(side[line.nth], look)
    }
}

/// A row that shows more of a file.
private struct WideButton<Content: View>: View {
    let name: String
    let icon: Glyph
    let width: CGFloat
    @ViewBuilder let content: Content
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 0, action: action) { isHovered in
            HStack(spacing: 8) {
                Icon(icon, 13)
                content
            }
            .foregroundStyle(isHovered ? look.high : look.dim)
            .padding(.horizontal, 12)
            .frame(width: width, height: 34, alignment: .leading)
            .background(look.ink(isHovered ? 0.04 : 0))
        }
    }
}

private struct LineOfCode: View {
    let line: ChangeLine
    let runs: [TextRun]

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            number(line.old)
            number(line.new)
            RichText(content: RichContent(runs: runs, size: 12.5, leading: 1.6, wrap: .never, isCode: true))
                .fixedSize()
                .padding(.leading, 6)
                .padding(.trailing, 16)
            Spacer(minLength: 0)
        }
        .frame(height: ChangeBody.line)
        .background { wash.allowsHitTesting(false) }
    }

    private func number(_ number: Int?) -> some View {
        Text(verbatim: number.map { String($0) } ?? "")
            .font(.code(12.5))
            .monospacedDigit()
            .foregroundStyle(line.kind == .same ? look.ghost : look.dim)
            .lineLimit(1)
            .fixedSize()
            .padding(.trailing, 10)
            .frame(width: 46, alignment: .trailing)
            .allowsHitTesting(false)
    }

    @ViewBuilder
    private var wash: some View {
        switch line.kind {
        case .same: Color.clear
        case .added:
            (look.isDark ? rgb(0x2ea043, 0.15) : rgb(0x1a7f37, 0.1))
                .overlay(alignment: .leading) { look.added.frame(width: 3) }
        case .removed:
            (look.isDark ? rgb(0xf85149, 0.13) : rgb(0xcf222e, 0.08))
                .overlay(alignment: .leading) { rgb(look.isDark ? 0xf85149 : 0xcf222e).frame(width: 3) }
        }
    }
}

/// The changed files beside their lines.
private struct ChangesList: View {
    let changes: ChangesModel

    @Environment(\.look) private var look

    var body: some View {
        let above = changes.scroll.place.offset
        let lit = changes.places().all.last { $0.top <= above + 8 }?.file.path
        ScrollView {
            VStack(spacing: 0) {
                ForEach(changes.files, id: \.path) { file in row(file, isLit: file.path == lit) }
            }
            .padding(6)
            .background(HoldsScroll(scroll: changes.listScroll))
        }
        .scrollIndicators(.never)
        .overlay(alignment: .topTrailing) { PageThumb(place: changes.listScroll.place) }
    }

    private func row(_ file: ChangeFile, isLit: Bool) -> some View {
        Press(file.path, radius: 8, hint: file.path) {
            changes.show(file)
        } content: { isHovered in
            HStack(spacing: 8) {
                Icon(file.look.icon, 14).foregroundStyle(look.dim)
                Line(file.name, 13).foregroundStyle(color(of: file)).modifier(AsWideAs(most: 127))
                Line(file.folder, 12).foregroundStyle(look.dim)
                Spacer(minLength: 0)
                FileCounts(file: file, gap: 4, font: .geist(12))
            }
            .padding(.horizontal, 8)
            .frame(height: 30)
            .background(box(8).fill(look.ink(isLit ? 0.09 : isHovered ? 0.06 : 0)))
            .opacity(changes.viewed.contains(file.path) ? 0.6 : 1)
        }
    }

    private func color(of file: ChangeFile) -> Color {
        switch file.status {
        case .added: look.added
        case .deleted: rgb(0xe5735f)
        case .renamed, .modified: look.high
        }
    }
}

/// What can be done with the changes, or with one of their files.
struct ChangesMenu: View {
    static let width: CGFloat = 240

    enum Which: Equatable {
        case compare, more
        /// With the file at this path.
        case file(String)
    }

    let app: AppModel
    let which: Which

    var body: some View {
        if let changes = app.workspace.changes, let shown = changes.look {
            MenuPageView {
                switch which {
                case .compare: compare(changes, shown)
                case .more: more(changes, shown)
                case .file(let path):
                    if let file = shown.files.first(where: { $0.path == path }) { one(file, changes, shown) }
                }
            }
        }
    }

    @ViewBuilder
    private func compare(_ changes: ChangesModel, _ shown: ChangesLook) -> some View {
        scope("Automatic", .auto, "what has changes", changes, shown)
        scope("Branch changes", .branch, "\(shown.base) → \(shown.branch ?? "branch")", changes, shown)
        scope("Uncommitted changes", .working, nil, changes, shown)
    }

    private func scope(
        _ name: String, _ scope: ChangesScope, _ note: String?, _ changes: ChangesModel, _ shown: ChangesLook
    ) -> some View {
        let ends: [MenuRow.End] = (note.map { [.note($0)] } ?? []) + (shown.scope == scope ? [.tick] : [])
        return row(name, ends: ends) { changes.compare(scope) }
    }

    @ViewBuilder
    private func more(_ changes: ChangesModel, _ shown: ChangesLook) -> some View {
        row("Expand all") { changes.foldAll(false) }
        row("Collapse all") { changes.foldAll(true) }
        MenuLine()
        row("Mark all as viewed") { changes.markAll() }
        row("Clear viewed") { changes.clearViewed() }
        MenuLine()
        row("Copy diff") { copyToPasteboard(changes.diff) }
        row(shown.isLoading ? "Refreshing…" : "Refresh") { changes.read() }
    }

    @ViewBuilder
    private func one(_ file: ChangeFile, _ changes: ChangesModel, _ shown: ChangesLook) -> some View {
        let isThere = file.status != .deleted
        let isViewed = changes.viewed.contains(file.path)
        if isThere { row("Open file") { app.openFile(changes.wholePath(file)) } }
        row("Copy path") { copyToPasteboard(changes.wholePath(file)) }
        row("Copy relative path") { copyToPasteboard(file.path) }
        if isThere, !shown.isRemote {
            row("Show in Finder") { app.core.showFolder(folder: changes.wholePath(file)) }
        }
        MenuLine()
        row(isViewed ? "Mark as not viewed" : "Mark as viewed") { changes.mark(file, isViewed: !isViewed) }
        row(changes.folded.contains(file.path) ? "Expand" : "Collapse") { changes.turn(file) }
    }

    private func row(
        _ name: String, ends: [MenuRow.End] = [], _ action: @escaping @MainActor () -> Void
    ) -> MenuRow {
        MenuRow(name, ends: ends) {
            app.closeMenu()
            action()
        }
    }
}

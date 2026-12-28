import FleetifyCore
import SwiftUI

/// The tree of the folders, or what was searched for in them, with the field
/// over it.
struct FileTree: View {
    let app: AppModel
    @Bindable var files: FilesModel
    let width: CGFloat

    @FocusState private var isInField: Bool
    @FocusState private var isOnRows: Bool
    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            filter
            rows
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { files.treeFrame = $0 }
        }
        .onChange(of: files.filterCalls) {
            // It may still say so after AppKit gave the keyboard to the text.
            isInField = false
            Task { isInField = true }
        }
    }

    private var filter: some View {
        let hint = "Filter, or ? to search"
        return HStack(spacing: 8) {
            Icon(.search, 14)
            TextField("", text: $files.query, prompt: Text(verbatim: hint).foregroundStyle(look.dim))
                .textFieldStyle(.plain)
                .font(.geist(13.5))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isInField)
                .accessibilityLabel("Filter files, or ? and a word to search inside them")
                .onKeyPress(.downArrow) {
                    guard count > 0 else { return .ignored }
                    files.at = 0
                    isOnRows = true
                    return .handled
                }
            if !files.query.isEmpty {
                Press("Clear filter", radius: 5, hint: "Clear") {
                    files.query = ""
                } content: { isHovered in
                    Icon(.x, 12)
                        .foregroundStyle(isHovered ? look.high : look.dim)
                        .frame(width: 20, height: 20)
                        .background(box(5).fill(look.ink(isHovered ? 0.1 : 0)))
                }
            }
        }
        .foregroundStyle(look.dim)
        .padding(.leading, 10)
        .padding(.trailing, 5)
        .frame(height: 30)
        .background(box(8).fill(look.ink(isInField ? 0.085 : 0.06)))
        .overlay(box(8).strokeBorder(look.ink(isInField ? 0.16 : 0), lineWidth: 1).allowsHitTesting(false))
        .contentShape(box(8))
        .onTapGesture { isInField = true }
        .padding(EdgeInsets(top: 8, leading: 8, bottom: 6, trailing: 8))
    }

    private var tree: [TreeRow] { files.look?.rows ?? [] }

    private var found: [FoundRow] {
        if case .rows(_, _, let rows) = files.look?.found { rows } else { [] }
    }

    private var isTree: Bool { files.look?.found == .tree }

    private var count: Int { isTree ? tree.count : found.count }

    @ViewBuilder private var rows: some View {
        switch files.look?.found {
        case .searching: note("Searching…")
        case .nothing(let why): note(why)
        case .tree where files.look?.rows == nil: note("Loading…")
        case .tree where tree.isEmpty: note("This folder is empty.")
        default: list
        }
    }

    private func note(_ says: String) -> some View {
        Text(verbatim: says)
            .font(.geist(12.5))
            .foregroundStyle(look.dim)
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .contentShape(Rectangle())
    }

    private var list: some View {
        ScrollViewReader { place in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if case .rows(let says?, _, _) = files.look?.found {
                        Line(says, 11.5)
                            .foregroundStyle(look.dim)
                            .padding(EdgeInsets(top: 2, leading: 10, bottom: 6, trailing: 10))
                    }
                    if isTree {
                        ForEach(Array(tree.enumerated()), id: \.element.path) { nth, row in treeRow(nth, row) }
                    } else {
                        ForEach(Array(found.enumerated()), id: \.offset) { nth, row in foundRow(nth, row) }
                    }
                }
                .padding(EdgeInsets(top: 0, leading: 6, bottom: 12, trailing: 6))
                .background(HoldsScroll(scroll: files.tree))
            }
            .scrollIndicators(.never)
            .overlay(alignment: .topTrailing) { PageThumb(place: files.tree.place) }
            .contentShape(Rectangle())
            // Also where macOS leads the keyboard only to fields.
            .focusable(true, interactions: .edit)
            .focusEffectDisabled()
            .focused($isOnRows)
            .onChange(of: isOnRows) { files.isOnRows = isOnRows }
            .onKeyPress(phases: [.down, .repeat]) { press($0, place) }
            .onHover { isHovered = $0 }
            .onChange(of: files.wanted, initial: true) { reveal(place) }
            .onChange(of: tree.count) { reveal(place) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Files")
    }

    /// Brings the row of the file that was opened in sight, once it is there.
    private func reveal(_ place: ScrollViewProxy) {
        guard let wanted = files.wanted, let nth = tree.firstIndex(where: { $0.path == wanted }) else { return }
        files.at = nth
        files.found(wanted)
        // The rows above may be new.
        Task { place.scrollTo(wanted) }
    }

    // MARK: The keys

    /// The arrows go through the rows, and open and close the folders.
    private func press(_ key: KeyPress, _ place: ScrollViewProxy) -> KeyPress.Result {
        guard count > 0, key.modifiers.isDisjoint(with: [.command, .control, .option, .shift]) else { return .ignored }
        let at = min(files.at ?? 0, count - 1)
        let isRow = { (nth: Int) in !isTree || tree[nth].kind != .nothing }
        let depth = { (nth: Int) in isTree ? tree[nth].depth : found[nth].isLine ? 1 : 0 }
        var isOpen: Bool?
        if isTree, case .folder(let open) = tree[at].kind { isOpen = open }
        let after = (at + 1..<max(count, at + 1)).first(where: isRow)
        let to: Int?
        switch key.key {
        case .downArrow: to = after
        case .upArrow: to = (0..<at).last(where: isRow)
        case .home: to = 0
        case .end: to = (0..<count).last(where: isRow)
        case .return, .space:
            open(at)
            return .handled
        case .rightArrow:
            if isOpen == false {
                open(at)
                return .handled
            }
            to = after
        case .leftArrow:
            if isOpen == true {
                open(at)
                return .handled
            }
            to = (0..<at).last { depth($0) < depth(at) }
        default: return .ignored
        }
        if let to {
            files.at = to
            if isTree { place.scrollTo(tree[to].path) } else { place.scrollTo(to) }
        }
        return .handled
    }

    private func open(_ nth: Int) {
        files.at = nth
        if !isTree {
            let row = found[nth]
            return files.open(row.path, line: row.line)
        }
        let row = tree[nth]
        switch row.kind {
        case .file: files.open(row.path)
        case .folder: files.turn(row.path)
        case .nothing: break
        }
    }

    // MARK: The rows

    private func color(of mark: FileMark) -> Color {
        switch mark {
        case .changed: rgb(look.isDark ? 0xe0b367 : 0xa8730c)
        case .new: rgb(look.isDark ? 0x73c991 : 0x2f8a4f)
        }
    }

    /// What every row has.
    private func row(
        _ nth: Int, _ name: String, isActive: Bool, height: CGFloat = FilesModel.row, indent: CGFloat,
        hint: String? = nil, @ViewBuilder _ content: @escaping () -> some View
    ) -> some View {
        Press(name, radius: 7, hint: hint) {
            isOnRows = true
            open(nth)
        } content: { isHovered in
            HStack(spacing: 7) { content() }
                .padding(.leading, indent)
                .padding(.trailing, 10)
                .frame(maxWidth: .infinity, minHeight: height, maxHeight: height, alignment: .leading)
                .background(box(7).fill(look.ink(isActive ? 0.09 : isHovered ? 0.05 : 0)))
                .overlay {
                    if isOnRows, files.at == nth {
                        box(7).strokeBorder(look.ink(0.28), lineWidth: 1.5)
                    }
                }
        }
        // The keys go through them, and Tab past them.
        .focusable(false)
    }

    private func guides(_ depth: UInt32) -> some View {
        ZStack(alignment: .leading) {
            ForEach(0..<Int(depth), id: \.self) { nth in
                look.ink(isHovered ? 0.11 : 0.07).frame(width: 1).offset(x: 17 + CGFloat(nth) * 12)
            }
        }
        .allowsHitTesting(false)
    }

    @ViewBuilder
    private func treeRow(_ nth: Int, _ row: TreeRow) -> some View {
        let indent = 10 + CGFloat(row.depth) * 12
        if row.kind == .nothing {
            Line("Empty", 12.5)
                .foregroundStyle(look.ghost)
                .padding(.leading, indent + 22)
                .frame(maxWidth: .infinity, minHeight: FilesModel.nothing, maxHeight: FilesModel.nothing, alignment: .leading)
                .overlay(alignment: .leading) { guides(row.depth) }
        } else {
            let tint = row.mark.map { color(of: $0) }
            let isActive = row.kind == .file && files.file?.path == row.path
            self.row(nth, row.name, isActive: isActive, indent: indent, hint: row.relative) {
                Group {
                    if case .folder(let isOpen) = row.kind {
                        Turning(isOpen: isOpen, 13, Motion.Easing.settle.animation(0.16)).foregroundStyle(look.dim)
                    } else {
                        TreeIcon(name: row.name).foregroundStyle(look.med)
                    }
                }
                .frame(width: 16)
                Line(row.name, 13.5).foregroundStyle(tint ?? look.high)
                Spacer(minLength: 0)
                if let mark = row.mark, let tint {
                    if row.kind == .file {
                        Line(mark == .new ? "U" : "M", 12, .semibold).foregroundStyle(tint).frame(width: 14)
                    } else {
                        Circle().fill(tint).frame(width: 6, height: 6).padding(.horizontal, 4)
                    }
                }
            }
            .overlay(alignment: .leading) { guides(row.depth) }
        }
    }

    @ViewBuilder
    private func foundRow(_ nth: Int, _ row: FoundRow) -> some View {
        if row.isLine {
            self.row(nth, row.text, isActive: false, height: 24, indent: 32) {
                Text(verbatim: "\(row.line ?? 1)")
                    .font(.code(11))
                    .foregroundStyle(look.ghost)
                    .frame(minWidth: 26, alignment: .trailing)
                marked(row.text, 12, look.med, isCode: true)
            }
        } else {
            let isName = row.line == nil
            let isActive = isName && files.file?.path == row.path
            self.row(nth, row.text, isActive: isActive, indent: 10, hint: row.relative) {
                TreeIcon(name: row.text).foregroundStyle(look.med).frame(width: 16)
                marked(row.text, 13.5, row.mark.map { color(of: $0) } ?? look.high, isPlain: !isName)
                Spacer(minLength: 0)
                if !row.folder.isEmpty {
                    Text(verbatim: row.folder)
                        .font(.geist(12))
                        .lineLimit(1)
                        .truncationMode(.head)
                        .foregroundStyle(look.dim)
                        .modifier(AsWideAs(most: 0.45 * (width - 22)))
                }
                if let count = row.count {
                    Line("\(count)", 11)
                        .foregroundStyle(look.med)
                        .padding(.horizontal, 5)
                        .frame(minWidth: 18, minHeight: 16, maxHeight: 16)
                        .background(box(9).fill(look.ink(0.08)))
                        .fixedSize()
                }
            }
        }
    }

    /// `text` with the first place of what is searched for marked.
    private func marked(
        _ text: String, _ size: CGFloat, _ color: Color, isCode: Bool = false, isPlain: Bool = false
    ) -> some View {
        var query = ""
        if !isPlain, case .rows(_, let marked, _) = files.look?.found { query = marked }
        let plain = TextLook(color: color, isCode: isCode)
        var mark = TextLook(color: look.high, isCode: isCode)
        mark.frame = TextFrame(fill: rgb(0xffc440, 0.28), line: nil, radius: 2, beside: 1)
        var isFirst = true
        let runs = searchedParts(text: text, query: query).map { part in
            defer { if part.isFound { isFirst = false } }
            return TextRun(text: part.text, look: part.isFound && isFirst ? mark : plain)
        }
        return RichText(content: RichContent(runs: runs, size: size, leading: 1.5, wrap: .never, isCode: isCode))
            .environment(\.pageTexts, nil)
            .allowsHitTesting(false)
            .fixedSize()
            .frame(maxWidth: .infinity, alignment: .leading)
            .clipped()
    }
}

private struct TreeIcon: View {
    let name: String

    var body: some View {
        switch treeGlyph(name: name) {
        case .note: Icon(.stickyNote, 14, stroke: 1.6)
        case .picture: Icon(.fileImage, 14, stroke: 1.6)
        case .code: Icon(.code, 14, stroke: 1.75)
        case .file: Icon(.file, 14, stroke: 1.6)
        }
    }
}

import AppKit
import FleetifyCore
import SwiftUI

/// Markdown as the chat shows it (`message/markdown-body.tsx`): `text` as one
/// block, with the space that it wants around it.
@MainActor
func markdown(_ text: String, _ look: Look, _ type: ChatType = .clean, isKept: Bool = true) -> Flow {
    let nodes = isKept ? ReadMarkdown.kept(text) : ReadMarkdown.read(text)
    let stacked = Stacked(flows: Writer(look: look, type: type).blocks(nodes, .page))
    return Flow(top: stacked.top, bottom: stacked.bottom) {
        if nodes.contains(where: \.hasNotes) { stacked.modifier(FollowsNotes()) } else { stacked }
    }
}

/// Markdown as a tree.
struct Marked {
    let kind: MarkdownKind
    let inside: [Marked]
    /// The anchors by which footnotes lead here.
    let anchors: [String]
    /// Whether footnotes lead here, or to something in it.
    let hasNotes: Bool

    init(_ node: MarkdownNode, inside: [Marked]) {
        (kind, anchors) = (node.kind, node.anchors)
        self.inside = inside
        hasNotes = !node.anchors.isEmpty || inside.contains(where: \.hasNotes)
    }
}

/// Where on the page the notes of one text are, and what refers to them.
@MainActor
private final class NotePlaces {
    var frames: [String: CGRect] = [:]
}

private struct NotePlacesKey: EnvironmentKey {
    static let defaultValue: NotePlaces? = nil
}

extension EnvironmentValues {
    fileprivate var notePlaces: NotePlaces? {
        get { self[NotePlacesKey.self] }
        set { self[NotePlacesKey.self] = newValue }
    }
}

/// Has the numbers of a text's footnotes lead to these, and their arrows back.
private struct FollowsNotes: ViewModifier {
    @State private var places = NotePlaces()
    /// None where the page isn't a chat's.
    @Environment(ChatModel.self) private var chat: ChatModel?
    @Environment(\.followLink) private var follow

    func body(content: Content) -> some View {
        content
            .environment(\.notePlaces, places)
            .environment(\.followLink) { [places, chat, follow] link in
                guard case .anchor(let name) = link else { return follow?(link) ?? () }
                // Below the header.
                if let frame = places.frames[name] { chat?.scroll.leave(to: frame.minY - 84) }
            }
    }
}

/// Tells where a block is that footnotes lead to.
private struct NotePlace: ViewModifier {
    let anchors: [String]

    @Environment(\.notePlaces) private var places

    func body(content: Content) -> some View {
        content.onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PageScroll.space)) } action: { frame in
            for name in anchors { places?.frames[name] = frame }
        }
    }
}

/// Reads markdown, each text once: a page is drawn more often than it changes.
@MainActor
enum ReadMarkdown {
    private static var known: [String: [Marked]] = [:]
    private static var ofPlugins: [String: [Marked]] = [:]

    static func kept(_ text: String) -> [Marked] {
        if let known = known[text] { return known }
        if known.count >= 500 { known.removeAll() }
        let read = read(text)
        known[text] = read
        return read
    }

    static func read(_ text: String) -> [Marked] {
        let nodes = readMarkdown(text: text)
        return tree(nodes[...])
    }

    /// What the maker of a plugin wrote.
    static func ofPlugin(_ text: String) -> [Marked] {
        if let known = ofPlugins[text] { return known }
        if ofPlugins.count >= 500 { ofPlugins.removeAll() }
        let read = tree(readPluginMarkdown(text: text)[...])
        ofPlugins[text] = read
        return read
    }

    /// The core gives the nodes in reading order, each with how many of those
    /// after it are inside of it.
    private static func tree(_ nodes: ArraySlice<MarkdownNode>) -> [Marked] {
        var trees: [Marked] = []
        var at = nodes.startIndex
        while at < nodes.endIndex {
            let end = at + 1 + nodes[at].inside
            trees.append(Marked(nodes[at], inside: tree(nodes[at + 1..<end])))
            at = end
        }
        return trees
    }
}

/// Makes blocks of markdown.
@MainActor
private struct Writer {
    let look: Look
    let type: ChatType

    /// How far a list's items are in.
    static let indent: CGFloat = 20

    /// What a text stands in.
    enum Around { case page, item, quote }

    func blocks(_ nodes: [Marked], _ around: Around) -> [Flow] {
        var flows: [Flow] = []
        var rest = nodes[...]
        while let first = rest.first {
            let inline = rest.prefix { $0.kind.isInline }
            if inline.isEmpty {
                let leads = around == .item && flows.isEmpty
                if let flow = block(first, around, leads: leads) { flows.append(noted(flow, first)) }
                rest = rest.dropFirst()
            } else {
                // Text that stands in no paragraph has no space around it.
                let color = around == .quote ? look.low : type.color(look)
                let leads = around == .item && flows.isEmpty
                flows.append(Flow { paragraph(Array(inline), color, leads: leads) })
                rest = rest.dropFirst(inline.count)
            }
        }
        return flows
    }

    /// Has the page find a block that footnotes lead to.
    private func noted(_ flow: Flow, _ node: Marked) -> Flow {
        guard !node.anchors.isEmpty else { return flow }
        return Flow(top: flow.top, bottom: flow.bottom) { flow.view.modifier(NotePlace(anchors: node.anchors)) }
    }

    /// `leads`: an item's marker stands beside it.
    private func block(_ node: Marked, _ around: Around, leads: Bool) -> Flow? {
        switch node.kind {
        case .paragraph: return Flow(bottom: type.gap) { paragraph(node.inside, type.color(look), leads: leads) }
        case .heading(let level): return heading(node, level)
        case .quote:
            let inside = Stacked(flows: blocks(node.inside, .quote))
            return Flow(top: max(inside.top, 14), bottom: max(inside.bottom, 14)) {
                inside
                    .padding(.leading, 18)
                    .overlay(alignment: .leading) {
                        Rectangle().fill(look.theme.color.border.strong).frame(width: 2)
                    }
            }
        case .list(let start): return list(node, start)
        case .codeBlock(let language, let text, let isDiagram):
            return Flow(top: 12, bottom: 12) {
                if isDiagram { Diagram(text: text) } else { CodeBlock(language: language, text: text) }
            }
        case .math(let tex, _): return math(tex, around)
        case .table: return Flow(top: 12, bottom: 12) { table(node) }
        case .rule: return Flow(top: 16, bottom: 16) { Rectangle().fill(look.cardLine).frame(height: 1) }
        default: return nil
        }
    }

    /// A formula in a block of its own.
    private func math(_ tex: String, _ around: Around) -> Flow {
        // Only a list gives it the size and colour of the text.
        let (size, leading, color) =
            switch around {
            case .item: (type.size, type.leading, type.color(look))
            case .quote: (Typography.Body.size, Typography.Body.leading, look.low)
            case .page: (Typography.Body.size, Typography.Body.leading, look.high)
            }
        guard let formula = Maths.formula(tex, isBlock: true) else {
            let tex = tex.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            let run = TextRun(text: tex, look: .unread(TextLook(color: color)))
            return Flow {
                RichText(content: RichContent(runs: [run], size: size, leading: leading, isSerif: type.isSerif))
            }
        }
        return Flow(top: size, bottom: size) { MathBlock(formula: formula, size: size, color: color) }
    }

    private func heading(_ node: Marked, _ level: UInt8) -> Flow {
        let sizes = type.headings
        var (size, weight, spacing, top, bottom): (CGFloat, Font.Weight, CGFloat, CGFloat, CGFloat) =
            switch level {
            case 1: (sizes[0], .bold, Typography.Tracking.minus25, 8, 12)
            // 650 on the web, which only a variable font has. A browser without
            // one takes the next heavier.
            case 2: (sizes[1], .bold, -0.018, 24, 10)
            case 3: (sizes[2], .semibold, Typography.Tracking.minus10, 18, 8)
            // The React UI gives these no look of their own.
            default: (Typography.Size.s13, .regular, 0, 0, 0)
            }
        if type.isPage {
            switch level {
            case 1: (weight, spacing, top, bottom) = (.semibold, 0, 0, 12)
            case 2: (weight, spacing, top, bottom) = (.semibold, 0, 24, 8)
            case 3: (weight, spacing, top, bottom) = (.semibold, 0, 18, 6)
            case 4: (weight, spacing, top, bottom) = (.semibold, 0, 14, 4)
            default: break
            }
        }
        let leading: CGFloat = type.isPage ? (level == 1 ? 1.3 : 1.65) : 1.5
        let hasLine = type.isPage && level == 2
        if type.isSerif, level <= 3 { (weight, spacing) = (.semibold, Typography.Tracking.minus10) }
        let runs = runs(node.inside, TextLook(color: look.high, weight: weight))
        return Flow(top: top, bottom: bottom) {
            RichText(
                content: RichContent(
                    runs: runs, size: size, leading: leading, spacing: spacing, isSerif: type.isSerif
                )
            )
            .padding(.bottom, hasLine ? 6 : 0)
            .overlay(alignment: .bottom) { if hasLine { look.line.frame(height: 1) } }
        }
    }

    // MARK: Lists

    private func list(_ node: Marked, _ start: UInt32?) -> Flow {
        let flows = node.inside.enumerated().map { nth, item in
            var nodes = item.inside
            var inside: [Flow] = []
            if case .listItem(let checked?) = item.kind {
                let text = leadingText(&nodes)
                inside.append(Flow { task(checked, text) })
            }
            let whole = Stacked(flows: inside + blocks(nodes, .item))
            let flow = Flow(top: whole.top, bottom: max(whole.bottom, 5)) {
                whole
                    .padding(.leading, Self.indent)
                    .overlayPreferenceValue(FirstLine.self, alignment: .topLeading) { lower in
                        marker(start.map { Int($0) + nth }).padding(.top, lower ?? 0)
                    }
                    // This item may be in another.
                    .transformPreference(FirstLine.self) { $0 = nil }
            }
            return noted(flow, item)
        }
        let all = Stacked(flows: flows)
        return Flow(top: all.top, bottom: max(all.bottom, type.gap)) { all }
    }

    /// Takes the text that an item starts with, in a paragraph or not.
    private func leadingText(_ nodes: inout [Marked]) -> [Marked] {
        if case .paragraph? = nodes.first?.kind { return nodes.removeFirst().inside }
        let inline = nodes.prefix { $0.kind.isInline }
        nodes.removeFirst(inline.count)
        return Array(inline)
    }

    /// An item's bullet, or its number, left of it.
    @ViewBuilder
    private func marker(_ number: Int?) -> some View {
        let color = type.hasPaleMarks ? look.dim : look.high
        if let number {
            Text(verbatim: "\(number). ")
                .font(type.font)
                .monospacedDigit()
                .foregroundStyle(color)
                .fixedSize()
                .frame(width: Self.indent, height: type.size * type.leading, alignment: .trailing)
        } else {
            Circle().fill(color)
                .frame(width: 5, height: 5)
                .padding(.leading, 4)
                .padding(.top, type.bulletTop)
                .allowsHitTesting(false)
        }
    }

    /// A task with its box, which can't be ticked here.
    private func task(_ isDone: Bool, _ text: [Marked]) -> some View {
        paragraph(text, type.color(look), leads: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.leading, TaskBox.side + 4)
            .overlayPreferenceValue(FirstLine.self, alignment: .topLeading) { lower in
                TaskBox(isDone: isDone).padding(.top, 6 + (lower ?? 0))
            }
    }

    // MARK: Text

    /// Text, with the images between it below each other. `leads`: an item's
    /// marker stands beside it.
    private func paragraph(_ nodes: [Marked], _ color: Color, leads: Bool = false) -> some View {
        var pieces: [Piece] = []
        var text: [Marked] = []
        for node in nodes {
            if case .image(let source, let description, _) = node.kind, source != .description {
                pieces += [.text(text), .image(source, description)]
                text = []
            } else {
                text.append(node)
            }
        }
        pieces.append(.text(text))
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(pieces.enumerated()), id: \.offset) { nth, piece in
                switch piece {
                case .text(let nodes):
                    let runs = runs(nodes, TextLook(color: color))
                    if !runs.isEmpty {
                        let content = RichContent(
                            runs: runs, size: type.size, leading: type.leading, isSerif: type.isSerif
                        )
                        RichText(content: content)
                            .modifier(TellsFirstLine(content: leads && nth == 0 ? content : nil))
                            .place(nth)
                    }
                case .image(let source, let description): MarkedImage(source: source, description: description)
                }
            }
        }
    }

    private enum Piece {
        case text([Marked])
        case image(ImageSource, String)
    }

    private func runs(_ nodes: [Marked], _ look: TextLook) -> [TextRun] {
        nodes.flatMap { runs($0, look) }
    }

    private func runs(_ node: Marked, _ style: TextLook) -> [TextRun] {
        var style = style
        switch node.kind {
        case .text(let text): return [TextRun(text: text, look: style)]
        case .break: return [TextRun(text: "\n", look: style)]
        case .code(let text):
            style.isCode = true
            style.scale = 0.86
            style.spacing = Typography.Tracking.minus5
            style.color = look.high
            style.frame = TextFrame(fill: look.srf, line: look.line, radius: 5, beside: 6, above: 2)
            return [TextRun(text: text, look: style)]
        case .math(let tex, _):
            guard let formula = Maths.formula(tex, isBlock: false) else {
                return [TextRun(text: tex, look: .unread(style))]
            }
            style.math = formula
            return [TextRun(text: tex, look: style)]
        case .image(_, let description, _): return [TextRun(text: description, look: style)]
        case .emphasis: style.isItalic = true
        case .strong:
            style.weight = .semibold
            style.color = look.high
        case .strikethrough: style.isStruck = true
        case .superscript:
            style.scale = 0.75
            style.raised = 0.5
        case .link(let target, _):
            style.color = rgb(0x58a6ff)
            style.link = target
        default: return []
        }
        return runs(node.inside, style)
    }

    // MARK: Tables

    private func table(_ node: Marked) -> some View {
        let rows = node.inside.map { row in
            let isHead = row.kind == .tableRow(header: true)
            let style = TextLook(color: isHead ? look.dim : look.high, weight: isHead ? .semibold : .regular)
            return row.inside.map { cell(runs($0.inside, style), isHead: isHead) }
        }
        return MarkedTable(rows: rows, isHead: node.inside.map { $0.kind == .tableRow(header: true) }).equatable()
    }

    private func cell(_ runs: [TextRun], isHead: Bool) -> RichContent {
        guard isHead else {
            return RichContent(runs: runs, size: Typography.Size.s13, leading: 1.45, isSerif: type.isSerif)
        }
        let runs = runs.map { run in
            var run = run
            if run.look.math == nil { run.text = run.text.uppercased() }
            return run
        }
        return RichContent(
            runs: runs, size: Typography.Size.s10_5, leading: 1.5, spacing: Typography.Tracking.plus60,
            isSerif: type.isSerif
        )
    }
}

extension MarkdownKind {
    /// It is part of a line of text.
    var isInline: Bool {
        switch self {
        case .text, .emphasis, .strong, .strikethrough, .superscript, .code, .break, .link, .image: true
        case .math(_, let isBlock): !isBlock
        default: false
        }
    }
}

// MARK: Formulas

extension TextLook {
    /// How a formula looks that can't be read, which shows as it is written.
    @MainActor
    fileprivate static func unread(_ look: TextLook) -> TextLook {
        var look = look
        look.color = rgb(Maths.look.unread)
        return look
    }
}

/// How much lower a formula makes the first line of an item, for what stands
/// beside that.
private struct FirstLine: PreferenceKey {
    static let defaultValue: CGFloat? = nil

    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) { value = value ?? nextValue() }
}

/// Tells how low the first line of a text is, of the one whose `content` it has.
private struct TellsFirstLine: ViewModifier {
    let content: RichContent?

    func body(content view: Content) -> some View {
        view.background {
            if let content, content.runs.contains(where: { $0.look.math != nil }) {
                GeometryReader { space in
                    Color.clear.preference(key: FirstLine.self, value: SetText(content).lowered(at: space.size.width))
                }
            }
        }
    }
}

/// A formula in the middle, with the numbers of its rows at the edge. One that
/// is wider than the text scrolls sideways.
private struct MathBlock: View {
    let formula: SetMath
    let size: CGFloat
    let color: Color

    var body: some View {
        let numbers = formula.numbers.map(content)
        // As much on both sides, so that the formula stays in the middle.
        let beside = numbers.map { SetText($0).most + em } ?? 0
        ViewThatFits(in: .horizontal) {
            RichText(content: content(formula))
                .place(0)
                .padding(.horizontal, beside)
                .frame(maxWidth: .infinity)
                .overlay(alignment: .trailing) { shown(numbers) }
            HStack(spacing: em) {
                WideText(content: content(formula), isOnSurface: false).place(0)
                shown(numbers)
            }
        }
    }

    private var em: CGFloat { size * CGFloat(Maths.look.scale) }

    /// Its line is as high as the formula, whatever the text's are.
    private func content(_ formula: SetMath) -> RichContent {
        let run = TextRun(text: formula.tex, look: TextLook(color: color, math: formula))
        return RichContent(runs: [run], size: size, leading: 0, wrap: .never)
    }

    /// They aren't part of what can be selected.
    @ViewBuilder
    private func shown(_ numbers: RichContent?) -> some View {
        if let numbers { RichText(content: numbers).fixedSize().environment(\.pageTexts, nil) }
    }
}

// MARK: What it draws

/// The box of a task: what a browser draws, on any page, for one that can't be
/// ticked.
struct TaskBox: View {
    static let side: CGFloat = 13

    let isDone: Bool

    var body: some View {
        box(1)
            .fill(isDone ? rgb(0xc0c0c0, 0xc9 / 255) : rgb(0xf6f6f6, 0xab / 255))
            .overlay {
                if isDone { Icon(.check, 11, stroke: 4).foregroundStyle(rgb(0xfafafa, 0xa2 / 255)) }
            }
            .padding(1)
            .overlay(box(2.5).strokeBorder(rgb(0xbcbcbc, 0xb0 / 255), lineWidth: 1))
            .frame(width: Self.side, height: Self.side)
            .allowsHitTesting(false)
    }
}

/// A block of code, with its language and a button to copy it.
struct CodeBlock: View {
    let language: String
    let text: String

    @State private var colors = CodeColors()
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Text(verbatim: language.isEmpty ? "code" : language)
                    .font(.code(Typography.Size.s10_5))
                    .foregroundStyle(look.dim)
                Spacer(minLength: 8)
                CopyButton(text: text)
            }
            .padding(EdgeInsets(top: 8, leading: 12, bottom: 2, trailing: 12))
            WideText(
                content: RichContent(
                    runs: colors.runs(of: text, in: language, look), size: Typography.Size.s12_5,
                    leading: 1.6, wrap: .never, isCode: true
                ),
                beside: 12, under: 12
            )
            .padding(.top, 4)
        }
        .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.cardLine)
    }
}

/// Boxes and arrows drawn with letters.
private struct Diagram: View {
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Words("FLOW", Typography.Size.s9_5, spacing: Typography.Tracking.plus100).foregroundStyle(look.dim)
                Spacer(minLength: 8)
                CopyButton(text: text)
            }
            .padding(EdgeInsets(top: 7, leading: 12, bottom: 3, trailing: 12))
            WideText(
                content: RichContent(
                    runs: runs, size: Typography.Size.s12_5, leading: 1.5, wrap: .never, isCode: true
                ),
                beside: 14, under: 12
            )
            .padding(.top, 6)
        }
        .onCard(radius: 10, look.theme.color.surface.sidebar.opacity(0.55), line: look.cardLine)
    }

    private var runs: [TextRun] {
        diagramParts(text: text).map { part in
            let color =
                switch part.kind {
                case .connector: rgb(0x40b478)
                case .state: look.high
                case .text: look.dim
                }
            return TextRun(text: part.text, look: TextLook(color: color, isCode: true))
        }
    }
}

/// A picture that is part of a text, read once as it appears.
private struct KeptPicture: View {
    let address: String
    let says: String

    @State private var picture: NSImage?

    var body: some View {
        ZStack {
            if let picture { Picture(picture, says: says) }
        }
        .onAppear { if picture == nil { picture = readPicture(in: address) } }
    }
}

/// An image in a text: drawn where it is part of the text itself, asked for
/// where it is on another server.
private struct MarkedImage: View {
    let source: ImageSource
    let description: String

    @Environment(\.look) private var look
    /// None on the page of a routine's run.
    @Environment(ChatModel.self) private var chat: ChatModel?

    var body: some View {
        switch source {
        case .load(let address):
            if let chat {
                if let picture = chat.picture(address, { address }) { Picture(picture, says: description) }
            } else {
                KeptPicture(address: address, says: description)
            }
        case .ask(let url, let host):
            // Another one waits for a press of its own.
            AskedPicture(address: url, host: host, description: description).id(url)
        case .description: EmptyView()
        }
    }
}

/// A picture on another server. That one learns that the user looks at this once
/// it is loaded, so a button asks first.
private struct AskedPicture: View {
    let address: String
    let host: String
    let description: String

    /// Where no chat keeps it.
    @State private var own: FetchedPicture?
    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(AppModel.self) private var app: AppModel?
    @Environment(ChatModel.self) private var chat: ChatModel?

    var body: some View {
        switch chat.map({ $0.fetched[address] }) ?? own {
        case .here(let picture): Picture(picture, says: description)
        case .missing: Paragraph(description, type.size).foregroundStyle(look.med)
        // It appears once it is here, and something has to until then.
        case .underway: Color.clear.frame(width: 0, height: 0)
        case nil:
            let name = "Load image from \(host)"
            Press(name, radius: 6, hint: description.isEmpty ? nil : description, action: load) { _ in
                Words(name, Typography.Size.s12)
                    .foregroundStyle(look.med)
                    .frame(height: Typography.Size.s12 * 1.5)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3)
                    .onCard(radius: 6, look.srf, line: look.cardLine)
            }
        }
    }

    private func load() {
        guard let app else { return }
        if let chat { return chat.fetch(address, from: app.core) }
        own = .underway
        Task { own = await app.core.fetchPicture(address) }
    }
}

/// A table, over the whole width.
private struct MarkedTable: View, Equatable {
    let rows: [[RichContent]]
    let isHead: [Bool]

    private static let beside: CGFloat = 14

    @Environment(\.look) private var look

    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.rows == other.rows && one.isHead == other.isHead
    }

    var body: some View {
        let columns = rows.map(\.count).max() ?? 0
        let cells = rows.enumerated().flatMap { row, cells in
            cells.enumerated().map { Cell(row: row, column: $0, content: $1) }
        }
        Columns(wants: wants(columns), lines: rows.count) {
            ForEach(cells, id: \.id) { cell in
                RichText(content: cell.content, isOnSurface: true)
                    .place(cell.row * columns + cell.column)
                    .padding(.horizontal, Self.beside)
                    .padding(.vertical, isHead[cell.row] ? 9 : 10)
                    .layoutValue(key: Columns.Spot.self, value: .cell(row: cell.row, column: cell.column))
            }
            // Each row has a line below it.
            ForEach(Array(rows.indices), id: \.self) { row in
                Rectangle().fill(look.cardLine).layoutValue(key: Columns.Spot.self, value: .line(below: row))
            }
        }
        .onCard(radius: 8, look.theme.color.surface.sidebar, line: look.cardLine)
    }

    private struct Cell {
        let row: Int
        let column: Int
        let content: RichContent

        var id: [Int] { [row, column] }
    }

    /// How wide each column is at least and at most.
    private func wants(_ columns: Int) -> [Columns.Want] {
        (0..<columns).map { column in
            let texts = rows.compactMap { $0.indices.contains(column) ? SetText($0[column]) : nil }
            return Columns.Want(
                least: (texts.map(\.least).max() ?? 0).rounded(.up) + 2 * Self.beside,
                most: (texts.map(\.most).max() ?? 0).rounded(.up) + 2 * Self.beside
            )
        }
    }
}

/// Shares the width out between a table's columns as a browser does.
private struct Columns: Layout {
    struct Want {
        let least: CGFloat
        let most: CGFloat
    }

    enum Spot: LayoutValueKey, Equatable {
        case cell(row: Int, column: Int)
        case line(below: Int)

        static let defaultValue = Spot.line(below: 0)
    }

    let wants: [Want]
    let lines: Int

    /// How wide each column is over `width`.
    private func widths(_ width: CGFloat) -> [CGFloat] {
        let least = wants.map(\.least).reduce(0, +)
        let most = wants.map(\.most).reduce(0, +)
        if most <= width, most > 0 { return wants.map { $0.most * width / most } }
        let part = most > least ? max((width - least) / (most - least), 0) : 0
        return wants.map { $0.least + ($0.most - $0.least) * part }
    }

    private func heights(_ subviews: Subviews, _ widths: [CGFloat]) -> [CGFloat] {
        var heights = [CGFloat](repeating: 0, count: lines)
        for view in subviews {
            guard case .cell(let row, let column) = view[Spot.self] else { continue }
            let size = view.sizeThatFits(ProposedViewSize(width: widths[column], height: nil))
            heights[row] = max(heights[row], size.height)
        }
        return heights
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let natural = wants.map(\.most).reduce(0, +)
        let width = proposal.width.flatMap { $0.isFinite ? $0 : nil } ?? natural
        let heights = heights(subviews, widths(width))
        return CGSize(width: width, height: heights.reduce(0, +) + CGFloat(lines))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let widths = widths(bounds.width)
        let heights = heights(subviews, widths)
        let left = widths.indices.map { bounds.minX + widths[..<$0].reduce(0, +) }
        let top = heights.indices.map { bounds.minY + heights[..<$0].reduce(0, +) + CGFloat($0) }
        for view in subviews {
            switch view[Spot.self] {
            case .cell(let row, let column):
                view.place(
                    at: CGPoint(x: left[column], y: top[row] + heights[row] / 2),
                    anchor: .leading,
                    proposal: ProposedViewSize(width: widths[column], height: nil)
                )
            case .line(let row):
                view.place(
                    at: CGPoint(x: bounds.minX, y: top[row] + heights[row]),
                    proposal: ProposedViewSize(width: bounds.width, height: 1)
                )
            }
        }
    }
}

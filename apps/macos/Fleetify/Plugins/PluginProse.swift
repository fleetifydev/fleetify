import AppKit
import FleetifyCore
import SwiftUI

/// A plugin's README or changelog, in markdown (`detail/markdown-image.tsx`). It
/// has the look that today's page gives it: all of one size and colour, with no
/// space between the parts. Whoever makes a plugin writes it, so a link leads only
/// to the web, and a picture is loaded apart from the app.
struct PluginProse: View {
    let page: PluginPageModel
    let text: String
    /// How high a line is, of its size.
    var leading: CGFloat = 1.6

    @Environment(\.look) private var look

    var body: some View {
        ProseBlocks(writer: ProseWriter(page: page, look: look, leading: leading), nodes: ReadMarkdown.ofPlugin(text))
            .frame(maxWidth: .infinity, alignment: .leading)
            .environment(\.followLink) { target in
                // The files that it could name are none of the user's.
                if case .external(let address) = target { openPage(address) }
            }
    }
}

/// What a text is drawn with.
@MainActor
private struct ProseWriter {
    static let size: CGFloat = 13

    let page: PluginPageModel
    let look: Look
    let leading: CGFloat

    func content(_ runs: [TextRun], wrap: RichContent.Wrap = .words) -> RichContent {
        RichContent(runs: runs, size: Self.size, leading: leading, wrap: wrap)
    }

    var plain: TextLook { TextLook(color: look.med) }

    /// Code as it is written.
    func code(_ text: String) -> RichContent {
        content([TextRun(text: text, look: TextLook(color: look.med, isCode: true))], wrap: .never)
    }

    func runs(_ nodes: [Marked], _ style: TextLook) -> [TextRun] { nodes.flatMap { runs($0, style) } }

    private func runs(_ node: Marked, _ style: TextLook) -> [TextRun] {
        var style = style
        switch node.kind {
        case .text(let text): return [TextRun(text: text, look: style)]
        case .break: return [TextRun(text: "\n", look: style)]
        case .math(let tex, _): return [TextRun(text: "$\(tex)$", look: style)]
        case .image(_, let description, _): return [TextRun(text: description, look: style)]
        case .code(let text):
            style.isCode = true
            return [TextRun(text: text, look: style)]
        case .emphasis: style.isItalic = true
        case .strong: style.weight = .bold
        case .strikethrough: style.isStruck = true
        case .superscript:
            style.scale = 0.75
            style.raised = 0.5
        case .link(let target, _): style.link = target
        default: return []
        }
        return runs(node.inside, style)
    }

    // MARK: Lines and pictures

    /// A piece of a paragraph.
    enum Piece {
        case text([TextRun])
        /// With the link that it is in.
        case picture(Marked, LinkTarget?)
    }

    /// Text, with the pictures in it on lines of their own.
    func pieces(_ nodes: [Marked]) -> [Piece] {
        var pieces: [Piece] = []
        for node in nodes { gather(node, plain, into: &pieces) }
        return pieces.compactMap { piece in
            guard case .text(let runs) = piece else { return piece }
            let trimmed = Self.trimmed(runs)
            return trimmed.isEmpty ? nil : .text(trimmed)
        }
    }

    private func gather(_ node: Marked, _ style: TextLook, into pieces: inout [Piece]) {
        if case .image(let source, _, _) = node.kind, source != .description {
            return pieces.append(.picture(node, style.link))
        }
        guard Self.holdsPicture(node) else {
            let more = runs(node, style)
            if case .text(let runs)? = pieces.last {
                pieces[pieces.count - 1] = .text(runs + more)
            } else {
                pieces.append(.text(more))
            }
            return
        }
        // What is around it changes how the rest of it looks.
        var style = style
        switch node.kind {
        case .emphasis: style.isItalic = true
        case .strong: style.weight = .bold
        case .strikethrough: style.isStruck = true
        case .link(let target, _): style.link = target
        default: break
        }
        for inside in node.inside { gather(inside, style, into: &pieces) }
    }

    private static func holdsPicture(_ node: Marked) -> Bool {
        node.inside.contains { inside in
            if case .image(let source, _, _) = inside.kind, source != .description { return true }
            return holdsPicture(inside)
        }
    }

    /// Without the spaces at its ends, where a picture was next to it.
    private static func trimmed(_ runs: [TextRun]) -> [TextRun] {
        guard !runs.allSatisfy({ $0.text.allSatisfy(\.isWhitespace) }) else { return [] }
        var runs = runs
        runs[0].text = String(runs[0].text.drop(while: \.isWhitespace))
        let last = runs.count - 1
        while runs[last].text.last?.isWhitespace == true { runs[last].text.removeLast() }
        return runs
    }
}

private struct ProseBlocks: View {
    let writer: ProseWriter
    let nodes: [Marked]

    /// Some that stand in a line, or one that doesn't.
    private enum Part {
        case line([Marked])
        case block(Marked)
    }

    private var parts: [Part] {
        var parts: [Part] = []
        for node in nodes {
            if !node.kind.isInline {
                parts.append(.block(node))
            } else if case .line(let before)? = parts.last {
                parts[parts.count - 1] = .line(before + [node])
            } else {
                parts.append(.line([node]))
            }
        }
        return parts
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(parts.enumerated()), id: \.offset) { nth, part in
                Group {
                    switch part {
                    case .line(let nodes): ProseLine(writer: writer, nodes: nodes)
                    case .block(let node): ProseBlock(writer: writer, node: node)
                    }
                }
                .place(nth)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct ProseBlock: View {
    let writer: ProseWriter
    let node: Marked

    var body: some View {
        switch node.kind {
        case .paragraph, .heading: ProseLine(writer: writer, nodes: node.inside)
        case .listItem(let checked?): task(checked)
        // Without marks before the items of a list, as today.
        case .quote, .list, .listItem: AnyView(ProseBlocks(writer: writer, nodes: node.inside))
        case .codeBlock(_, let text, _): code(text.hasSuffix("\n") ? String(text.dropLast()) : text)
        case .math(let tex, _): code("$$\n\(tex)\n$$")
        // Its cells can't be selected, as today.
        case .table: ProseTable(writer: writer, node: node).environment(\.pageTexts, nil)
        case .rule: writer.look.theme.color.border.sidebar.frame(height: 1)
        default: EmptyView()
        }
    }

    /// What is wider than the page scrolls sideways.
    private func code(_ text: String) -> some View {
        WideText(content: writer.code(text), isOnSurface: true)
    }

    private func task(_ isDone: Bool) -> some View {
        var nodes = node.inside
        var text: [Marked] = []
        if case .paragraph? = nodes.first?.kind {
            text = nodes.removeFirst().inside
        } else {
            text = Array(nodes.prefix { $0.kind.isInline })
            nodes.removeFirst(text.count)
        }
        return VStack(alignment: .leading, spacing: 0) {
            ProseLine(writer: writer, nodes: text)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, TaskBox.side + 3.5)
                .overlay(alignment: .topLeading) { TaskBox(isDone: isDone).padding(.top, 1) }
                .place(0)
            AnyView(ProseBlocks(writer: writer, nodes: nodes)).place(1)
        }
    }
}

/// Text, with the pictures in it on lines of their own.
private struct ProseLine: View {
    let writer: ProseWriter
    let nodes: [Marked]

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(writer.pieces(nodes).enumerated()), id: \.offset) { nth, piece in
                switch piece {
                case .text(let runs): RichText(content: writer.content(runs), isOnSurface: true).place(nth)
                case .picture(let node, let link): ProsePicture(page: writer.page, node: node, link: link)
                }
            }
        }
    }
}

/// A picture: itself, what it is of, or a button that loads it.
private struct ProsePicture: View {
    let page: PluginPageModel
    let node: Marked
    let link: LinkTarget?

    @Environment(\.look) private var look

    var body: some View {
        if case .image(let source, let description, let title) = node.kind {
            switch source {
            case .load(let address):
                shown(address, description, title).onAppear { page.load(address) }
            case .ask(let address, let host):
                if page.pictures[address] == nil {
                    ask(address, host, description)
                } else {
                    shown(address, description, title)
                }
            case .description: EmptyView()
            }
        }
    }

    @ViewBuilder
    private func shown(_ address: String, _ description: String, _ title: String?) -> some View {
        switch page.pictures[address] {
        case .here(let picture):
            if case .external(let to)? = link {
                Press(description, radius: 2, ring: .own, hint: title) {
                    openPage(to)
                } content: { _ in
                    Picture(picture, says: description)
                }
            } else {
                Picture(picture, says: description).help(title ?? "")
            }
        case .missing: Paragraph(description, ProseWriter.size, leading: 1.6).foregroundStyle(look.med)
        // It appears once it is here, and something has to until then.
        case .underway, nil: Color.clear.frame(width: 0, height: 0)
        }
    }

    /// The button that loads a picture of a host that isn't known: that host
    /// learns then that the user looks at this.
    private func ask(_ address: String, _ host: String, _ description: String) -> some View {
        let name = "Load image from \(host)"
        return Press(name, radius: 6, ring: .own, hint: description.isEmpty ? nil : description) {
            page.load(address)
        } content: { _ in
            Line(name, 12)
                .foregroundStyle(look.med)
                .padding(.vertical, 3)
                .padding(.horizontal, 9)
                .onCard(radius: 6, look.srf, line: look.theme.color.border.sidebar)
        }
    }
}

// MARK: Tables

/// A table without lines, its columns as wide as what is in them. One that can't
/// be made narrow enough scrolls sideways.
private struct ProseTable: View {
    let writer: ProseWriter
    let node: Marked

    private struct Cell {
        let id: Int
        let content: RichContent
        let place: ProseColumns.Spot
    }

    var body: some View {
        let cells = cells
        let columns = (cells.map(\.place.column).max() ?? -1) + 1
        let wants = (0..<columns).map { column in
            let texts = cells.filter { $0.place.column == column }.map { SetText($0.content) }
            return ProseColumns.Want(
                least: (texts.map(\.least).max() ?? 0).rounded(.up),
                most: (texts.map(\.most).max() ?? 0).rounded(.up)
            )
        }
        ViewThatFits(in: .horizontal) {
            table(cells, wants).frame(minWidth: wants.map(\.least).reduce(0, +), alignment: .leading)
            SidewaysScroll { table(cells, wants).frame(width: wants.map(\.least).reduce(0, +)) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func table(_ cells: [Cell], _ wants: [ProseColumns.Want]) -> some View {
        ProseColumns(wants: wants) {
            ForEach(cells, id: \.id) { cell in
                RichText(content: cell.content, isOnSurface: true)
                    .layoutValue(key: ProseColumns.Spot.self, value: cell.place)
            }
        }
    }

    private var cells: [Cell] {
        var cells: [Cell] = []
        for (row, inside) in node.inside.enumerated() {
            let isHead = inside.kind == .tableRow(header: true)
            var style = writer.plain
            if isHead { style.weight = .bold }
            for (column, cell) in inside.inside.enumerated() {
                let side: ProseColumns.Side =
                    switch cell.kind {
                    case .tableCell(.center): .middle
                    case .tableCell(.right): .end
                    case .tableCell(.start) where isHead: .middle
                    default: .start
                    }
                // A picture in it says what it is of.
                let content = writer.content(writer.runs(cell.inside, style))
                let place = ProseColumns.Spot(row: row, column: column, side: side)
                cells.append(Cell(id: cells.count, content: content, place: place))
            }
        }
        return cells
    }
}

private struct ProseColumns: Layout {
    struct Want {
        let least: CGFloat
        let most: CGFloat
    }

    enum Side { case start, middle, end }

    struct Spot: LayoutValueKey, Equatable {
        var row = 0
        var column = 0
        var side = Side.start

        static let defaultValue = Spot()
    }

    let wants: [Want]

    /// How wide each column is over `width`.
    private func widths(_ width: CGFloat) -> [CGFloat] {
        let (least, most) = (wants.map(\.least).reduce(0, +), wants.map(\.most).reduce(0, +))
        if most <= width { return wants.map(\.most) }
        let part = most > least ? max((width - least) / (most - least), 0) : 0
        return wants.map { $0.least + ($0.most - $0.least) * part }
    }

    private func heights(_ subviews: Subviews, _ widths: [CGFloat]) -> [CGFloat] {
        var heights: [CGFloat] = []
        for view in subviews {
            let spot = view[Spot.self]
            while heights.count <= spot.row { heights.append(0) }
            let size = view.sizeThatFits(ProposedViewSize(width: widths[spot.column], height: nil))
            heights[spot.row] = max(heights[spot.row], size.height)
        }
        return heights
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let widths = widths(proposal.width ?? wants.map(\.least).reduce(0, +))
        return CGSize(width: widths.reduce(0, +), height: heights(subviews, widths).reduce(0, +))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let widths = widths(bounds.width + 0.01)
        let heights = heights(subviews, widths)
        for view in subviews {
            let spot = view[Spot.self]
            let left = bounds.minX + widths[..<spot.column].reduce(0, +)
            let middle = bounds.minY + heights[..<spot.row].reduce(0, +) + heights[spot.row] / 2
            let proposal = ProposedViewSize(width: widths[spot.column], height: nil)
            let free = max(0, widths[spot.column] - view.sizeThatFits(proposal).width)
            let shift = spot.side == .start ? 0 : spot.side == .middle ? free / 2 : free
            view.place(at: CGPoint(x: left + shift, y: middle), anchor: .leading, proposal: proposal)
        }
    }
}

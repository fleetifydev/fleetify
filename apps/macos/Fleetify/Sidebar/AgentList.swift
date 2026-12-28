import FleetifyCore
import SwiftUI

/// The sessions under their headings (`.side-agents`).
struct AgentList: View {
    let model: AppModel

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        Group {
            if !model.list.entries.isEmpty {
                VStack(alignment: .leading, spacing: 0) {
                    let blocks = Block.all(in: model.list.entries)
                    // The place that pins has to be there even with nothing
                    // pinned yet.
                    if blocks.first?.isPinned != true { PinZone(model: model) }
                    ForEach(Array(blocks.enumerated()), id: \.element.id) { index, block in
                        BlockView(model: model, block: block, isFirst: index == 0, isRevealed: isHovered)
                    }
                }
                .overlay(alignment: .topTrailing) { options }
            } else if model.list.loaded, model.start == .up {
                Paragraph("Agents you start show up here, grouped by project.", 12.5)
                    .foregroundStyle(look.dim)
                    .padding(.horizontal, 10)
            }
        }
        .padding(.bottom, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onHover { isHovered = $0 }
    }

    /// The "…" at the list's top right.
    private var options: some View {
        OptionsButton(model: model)
            .opacity(isHovered ? 1 : 0)
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
            .padding(.trailing, 4)
    }
}

private struct OptionsButton: View {
    let model: AppModel

    @State private var frame = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        Press("List options", radius: 5, hint: "List options") {
            model.open(.list(at: CGPoint(x: frame.minX - 196, y: frame.maxY + 4)))
        } content: { isHovered in
            Icon(.ellipsis, 15)
                .foregroundStyle(isHovered ? look.high : look.ghost)
                .frame(width: 24, height: 24)
                .background(box(5).fill(look.ink(isHovered ? 0.08 : 0)))
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { frame = $0 }
    }
}

/// A heading and what is under it, out of the core's flat list.
private struct Block: Identifiable {
    enum Heading {
        case pinned(count: Int)
        case group(SessionGroup)
    }

    enum Item: Identifiable {
        /// The quiet name of a group within the pinned ones.
        case name(String)
        case session(SessionRow, nested: [Nested])

        var id: String {
            switch self {
            case .name(let name): "name \(name)"
            case .session(let row, _): "session \(row.id)"
            }
        }
    }

    enum Nested: Identifiable {
        case session(SessionRow)
        case subagent(sessionId: String, agent: Subagent)

        var id: String {
            switch self {
            case .session(let row): "session \(row.id)"
            case .subagent(let session, let agent): "agent \(session) \(agent.id)"
            }
        }
    }

    let heading: Heading?
    var items: [Item] = []

    var id: String {
        switch heading {
        case .pinned: "pinned"
        case .group(let group): "group \(group.name)"
        case nil: "all"
        }
    }

    var isPinned: Bool {
        if case .pinned = heading { true } else { false }
    }

    static func all(in entries: [SessionListEntry]) -> [Block] {
        var blocks: [Block] = []
        func add(_ item: Item) {
            if blocks.isEmpty { blocks.append(Block(heading: nil)) }
            blocks[blocks.count - 1].items.append(item)
        }
        /// Puts it under the session above, if there is one.
        func nest(_ nested: Nested) -> Bool {
            guard let last = blocks.indices.last,
                case .session(let row, var others) = blocks[last].items.last
            else { return false }
            others.append(nested)
            blocks[last].items[blocks[last].items.count - 1] = .session(row, nested: others)
            return true
        }
        for entry in entries {
            switch entry {
            case .pinned(let count): blocks.append(Block(heading: .pinned(count: count)))
            case .group(let group): blocks.append(Block(heading: .group(group)))
            case .pinnedGroup(let name): add(.name(name))
            case .session(let row):
                if !row.nested || !nest(.session(row)) { add(.session(row, nested: [])) }
            case .subagent(let session, let agent):
                _ = nest(.subagent(sessionId: session, agent: agent))
            }
        }
        return blocks
    }
}

private struct BlockView: View {
    let model: AppModel
    let block: Block
    let isFirst: Bool
    /// The pointer is over the list: counts and chevrons show.
    let isRevealed: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            switch block.heading {
            case .pinned(let count):
                HeadingRow(name: "Pinned", count: count, isRevealed: isRevealed)
                    .padding(.top, isFirst ? 0 : 8)
                rows
                PinZone(model: model)
            case .group(let group):
                GroupHeading(model: model, group: group, isRevealed: isRevealed)
                    .padding(.top, isFirst ? 0 : 8)
                Fold(isOpen: !group.folded) { rows }
            case nil:
                rows
            }
        }
    }

    private var rows: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(block.items) { item in
                switch item {
                case .name(let name): PinnedGroupName(name: name)
                case .session(let row, let nested):
                    SessionRowView(model: model, row: row)
                    if !nested.isEmpty {
                        Fold(isOpen: !row.nestFolded) { Nest(model: model, nested: nested) }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct PinnedGroupName: View {
    let name: String

    @Environment(\.look) private var look

    var body: some View {
        Words(name, 11)
            .foregroundStyle(look.ghost)
            .frame(height: 11 * Typography.Body.leading)
            .padding(EdgeInsets(top: 6, leading: 10, bottom: 2, trailing: 10))
    }
}

/// What a session started, under it, beside a line.
private struct Nest: View {
    let model: AppModel
    let nested: [Block.Nested]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(nested) { nested in
                switch nested {
                case .session(let row): SessionRowView(model: model, row: row)
                case .subagent(let session, let agent):
                    SubagentRow(agent: agent) {
                        model.open(session)
                        model.core.lookAtAgent(sessionId: session, agentId: agent.id)
                    }
                }
            }
        }
        .padding(.leading, 8)
        .overlay(alignment: .leading) {
            Rectangle().fill(look.ink(0.1)).frame(width: 1)
        }
        .padding(.leading, 14)
    }
}

// MARK: Headings

/// The heading of a group, which folds its rows away.
private struct GroupHeading: View {
    let model: AppModel
    let group: SessionGroup
    let isRevealed: Bool

    /// Tells this view from another one of the same group.
    @State private var view = UUID()
    @Environment(\.isUnfolded) private var isUnfolded

    var body: some View {
        let title = "\(group.folded ? "Show" : "Fold") \(group.name)"
        Press(group.name, radius: 6, hint: title) {
            model.sessions.foldGroup(name: group.name, folded: !group.folded)
        } content: { isHovered in
            HeadingRow(
                name: group.name,
                count: group.count,
                folded: group.folded,
                hasAlert: group.alert,
                isRevealed: isRevealed,
                isHovered: isHovered
            )
        }
        .onGeometryChange(for: CGRect.self) { [isUnfolded] in
            isUnfolded ? $0.frame(in: .named(Shell.space)) : .null
        } action: {
            model.rows.placeHeading(group.name, $0, by: view)
        }
        .onDisappear { model.rows.placeHeading(group.name, .null, by: view) }
    }
}

/// The words of a heading (`.side-grp`).
private struct HeadingRow: View {
    let name: String
    let count: Int
    /// Whether its rows are folded away. Nothing for one that doesn't fold.
    var folded: Bool?
    /// A session in it waits for the user while it is folded.
    var hasAlert = false
    let isRevealed: Bool
    var isHovered = false

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 5) {
            Words(name, 12, .medium).foregroundStyle(isHovered ? look.high : look.dim)
            if hasAlert {
                Circle().fill(look.high.opacity(0.8)).frame(width: 5, height: 5)
            }
            Words(String(count), 11, .medium)
                .monospacedDigit()
                .foregroundStyle(look.ghost)
                .fixedSize()
                .opacity(isRevealed ? 1 : 0)
            if let folded {
                Icon(.chevronDown, 11, stroke: 2.2)
                    .foregroundStyle(look.ghost)
                    .rotationEffect(.degrees(folded ? -90 : 0))
                    .moves(Motion.Easing.ease.animation(0.18), with: folded)
                    .opacity(folded || isRevealed ? 1 : 0)
            }
            Spacer(minLength: 0)
        }
        .moves(Motion.Easing.ease.animation(0.15), with: isRevealed)
        .padding(.leading, 10)
        .padding(.trailing, 34)
        .frame(height: 26)
    }
}

// MARK: Dragging

/// While a session is dragged: the place that pins it, or unpins it.
private struct PinZone: View {
    let model: AppModel

    @Environment(\.look) private var look

    var body: some View {
        if let dragged = model.rows.dragged {
            let isOver = model.rows.isOverPinZone
            HStack(spacing: 9) {
                Icon(dragged.pinned ? .pinOff : .pin, 13)
                Words(dragged.pinned ? "Drop here to unpin" : "Drop here to pin", 12.5)
                Spacer(minLength: 0)
            }
            .foregroundStyle(isOver ? look.high : look.dim)
            .padding(.horizontal, 10)
            .frame(height: 32)
            .background(box(8).fill(look.ink(isOver ? 0.06 : 0)))
            .overlay {
                box(8).strokeBorder(
                    look.ink(isOver ? 0.3 : 0.18),
                    style: StrokeStyle(lineWidth: 1, dash: [3, 3])
                )
            }
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.rows.pinZone = $0
            }
            .padding(.vertical, 2)
        }
    }
}

/// The dragged session's title, under the pointer.
struct DraggedTitle: View {
    let row: RowsModel.DraggedRow
    let rows: RowsModel

    @Environment(\.look) private var look

    var body: some View {
        Words(row.title, 13.5, spacing: -0.006)
            .foregroundStyle(look.ink(0.9))
            .padding(.horizontal, 10)
            .frame(width: row.width, height: 31, alignment: .leading)
            .background(box(8).fill(look.ink(0.05)))
            .opacity(0.8)
            .offset(x: rows.dragPoint.x - row.grip.width, y: rows.dragPoint.y - row.grip.height)
            .allowsHitTesting(false)
    }
}

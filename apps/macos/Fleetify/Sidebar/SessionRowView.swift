import FleetifyCore
import SwiftUI

/// A session in the list (`.agent-row`): its title and how it is, then what it
/// is at. A nested one has the first line only.
struct SessionRowView: View {
    let model: AppModel
    let row: SessionRow

    @State private var isHovered = false
    /// Tells this view from another one of the same session.
    @State private var view = UUID()
    @Environment(\.look) private var look
    @Environment(\.isUnfolded) private var isUnfolded

    private var rows: RowsModel { model.rows }

    var body: some View {
        // What can be pressed in the row lies over the button that the row is.
        ZStack(alignment: .topLeading) {
            Press(row.title, radius: 8) {
                if rows.takesPress { model.open(row.id) }
            } content: { _ in
                box(8).fill(look.ink(row.open ? 0.085 : isHovered ? 0.05 : 0))
            }
            .accessibilityAddTraits(row.open ? .isSelected : [])
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    title
                    if row.nest > 0 { NestButton(model: model, row: row) }
                    if isHovered {
                        UnderPointer(model: model, row: row)
                    } else {
                        AtRest(row: row).allowsHitTesting(false)
                    }
                }
                .frame(height: 18)
                if !row.nested {
                    Words(row.line, 12)
                        .foregroundStyle(row.state == .waiting ? look.med : look.dim)
                        .frame(height: 16)
                        .allowsHitTesting(false)
                }
            }
            .padding(.horizontal, 10)
            .padding(.top, row.nested ? 5 : 6)
            .padding(.bottom, row.nested ? 5 : 7)
        }
        .fixedSize(horizontal: false, vertical: true)
        .opacity(rows.dragged?.id == row.id ? 0.4 : 1)
        .overlay(alignment: .top) {
            if rows.dropTarget == row.id {
                box(1).fill(look.high).frame(height: 2).padding(.horizontal, 8).allowsHitTesting(false)
            }
        }
        .onHover { isOver in
            isHovered = isOver
            rows.hover(row.id, isOver) { [model] in model.isCovered }
        }
        .simultaneousGesture(drag)
        .onGeometryChange(for: CGRect.self) { [isUnfolded] in
            isUnfolded ? $0.frame(in: .named(Shell.space)) : .null
        } action: {
            rows.place(row.id, $0, by: view)
        }
        .onDisappear { rows.place(row.id, .null, by: view) }
    }

    private var title: some View {
        let color = row.open ? look.high : row.nested ? look.med : look.ink(0.9)
        return Words(row.title, row.nested ? 13 : 13.5, row.open ? .medium : .regular, spacing: -0.006)
            .foregroundStyle(color)
            .frame(maxWidth: .infinity, alignment: .leading)
            .allowsHitTesting(false)
            // The button says it.
            .accessibilityHidden(true)
    }

    private var drag: some Gesture {
        DragGesture(minimumDistance: 4, coordinateSpace: .named(Shell.space))
            .onChanged { drag in
                let pane = model.paneTarget(at: drag.location)
                rows.drag(row, from: drag.startLocation, to: drag.location, pane: pane) { target in
                    model.sessions.canDrop(dragged: row.id, target: target)
                }
            }
            .onEnded { _ in
                guard let (dragged, place) = rows.drop() else { return }
                switch place {
                case .on(let target): model.sessions.dropOn(dragged: dragged.id, target: target)
                case .onPinZone: model.sessions.pin(sessionId: dragged.id, pinned: !dragged.pinned)
                case .onPane(let target): model.drop(dragged.id, on: target)
                }
            }
    }
}

/// How many are nested under a session, and the way to fold them.
private struct NestButton: View {
    let model: AppModel
    let row: SessionRow

    @Environment(\.look) private var look

    var body: some View {
        let name = row.nestFolded ? "Show nested sessions" : "Hide nested sessions"
        Press(name, radius: 6, hint: name) {
            model.sessions.foldNest(sessionId: row.id, folded: !row.nestFolded)
        } content: { isHovered in
            HStack(spacing: 3) {
                Icon(.chevronDown, 12, stroke: 2.2)
                    .rotationEffect(.degrees(row.nestFolded ? -90 : 0))
                    .moves(Motion.Easing.ease.animation(0.18), with: row.nestFolded)
                Icon(.workflow, 12, stroke: 1.8)
                Words(String(row.nest), 11.5).monospacedDigit()
            }
            .foregroundStyle(isHovered ? look.high : look.dim)
            .padding(.leading, 3)
            .padding(.trailing, 5)
            .frame(height: 18)
            .background(box(6).fill(look.ink(isHovered ? 0.08 : 0)))
        }
        .fixedSize()
    }
}

/// At a session's end while the pointer is elsewhere: what it needs, that it
/// works, or when it was last used.
private struct AtRest: View {
    let row: SessionRow

    @Environment(\.look) private var look

    var body: some View {
        switch row.state {
        case .waiting: pill("Your turn", look.high, 0.12)
        case .error: pill("Failed", look.med, 0.06)
        case .running, .starting: Spinner(size: 11, stroke: 1.7, color: look.med).fixedSize()
        case .idle:
            HStack(spacing: 4) {
                if row.pinned { Icon(.pin, 10) }
                Words(row.ago, 11.5).monospacedDigit()
            }
            .foregroundStyle(look.ghost)
            .fixedSize()
        }
    }

    private func pill(_ words: String, _ color: Color, _ strength: Double) -> some View {
        Words(words, 11, .medium, spacing: 0.01)
            .foregroundStyle(color)
            .padding(.horizontal, 7)
            .frame(height: 18)
            .background(box(9).fill(look.ink(strength)))
            .overlay(box(9).strokeBorder(look.ink(0.14), lineWidth: 0.5))
            .fixedSize()
    }
}

/// At its end under the pointer: the agent, its key and the way to its menu.
private struct UnderPointer: View {
    let model: AppModel
    let row: SessionRow

    @State private var frame = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        // It has the shortcut's place.
        let amount = model.core.sessionUsed(sessionId: row.id, isWhole: false)?.amount
        HStack(spacing: 6) {
            Group {
                Logo(tool: row.tool, size: 12).foregroundStyle(look.high)
                if let amount {
                    Text(verbatim: amount).font(.code(10.5)).foregroundStyle(look.dim)
                } else if let key = row.shortcut {
                    Words("⌘\(key)", 10).foregroundStyle(look.ghost)
                }
            }
            .allowsHitTesting(false)
            Press("More actions", radius: 5, hint: "More actions") {
                model.open(.session(SessionMenuOf(row), at: CGPoint(x: frame.midX, y: frame.midY)))
            } content: { isHovered in
                Icon(.ellipsis, 15)
                    .foregroundStyle(isHovered ? look.high : look.ghost)
                    .frame(width: 20, height: 20)
                    .background(box(5).fill(look.ink(isHovered ? 0.08 : 0)))
            }
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { frame = $0 }
            .padding(.trailing, -4)
        }
        .fixedSize()
    }
}

/// An agent that a session started within itself. It has no page of its own.
struct SubagentRow: View {
    let agent: Subagent
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(agent.title, radius: 8, action: action) { isHovered in
            HStack(spacing: 8) {
                Words(agent.title, 13, spacing: -0.006)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Group {
                    switch agent.state {
                    case .running: Spinner(size: 11, stroke: 1.7, color: look.med)
                    case .done: Words("Done", 11.5)
                    case .failed: Words("Failed", 11.5)
                    case .stopped: Words("Stopped", 11.5)
                    }
                }
                .foregroundStyle(look.ghost)
                .fixedSize()
            }
            .frame(height: 18)
            .padding(.vertical, 5)
            .padding(.horizontal, 10)
            .background(box(8).fill(look.ink(isHovered ? 0.05 : 0)))
        }
    }
}

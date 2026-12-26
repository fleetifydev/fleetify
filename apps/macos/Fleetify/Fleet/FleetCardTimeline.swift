import FleetifyCore
import SwiftUI

// What the agent did, on an open card: its turns with their steps, and the files
// it changed (`fleet/card-body.tsx`).

/// Something of a card that unfolds.
private struct CardUnfold<Content: View>: View {
    let isOpen: Bool
    @ViewBuilder let content: () -> Content

    var body: some View {
        Unfold(
            isOpen: isOpen,
            height: Motion.Easing.settle.animation(isOpen ? 0.34 : 0.32),
            fade: Motion.Easing.ease.animation(0.24),
            content: content
        )
    }
}

struct FleetCardTimeline: View {
    let work: FleetWork
    let map: FleetMapModel
    let opened: FleetCardLook

    @Environment(\.cardScale) private var scale

    var body: some View {
        CardGroup("Timeline", count: work.turnCount) {
            if work.earlier > 0 {
                CardLink(work.showsEarlier ? "Latest" : "Earlier (\(work.earlier))") {
                    map.showEarlier(work.id, !work.showsEarlier)
                }
            }
        } content: {
            CardColumn(2) {
                ForEach(work.turns, id: \.id) { turn in
                    let isLast = turn.id == work.turns.last?.id
                    TurnView(
                        session: work.id, turn: turn, isLast: isLast, writes: isLast ? work.writes : nil, map: map,
                        opened: opened
                    )
                }
            }
        }
    }
}

/// A thing the user asked, and below it what came of it.
private struct TurnView: View {
    let session: String
    let turn: FleetWorkTurn
    let isLast: Bool
    /// What the agent writes right now.
    let writes: String?
    let map: FleetMapModel
    let opened: FleetCardLook

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        let isOpen = opened.turns[turn.id] ?? isLast
        VStack(alignment: .leading, spacing: 0) {
            Press(turn.ask, radius: 7 * scale) {
                opened.turns[turn.id] = !isOpen
            } content: { isHovered in
                head(isOpen)
                    .background(box(7 * scale).fill(look.srf.opacity(isHovered ? 1 : 0)))
                    .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
            }
            .accessibilityValue(isOpen ? "Open" : "Closed")
            CardUnfold(isOpen: isOpen) { kids }
        }
    }

    private var edge: Color {
        turn.hasFailed ? FleetInk.red : look.high.opacity(turn.isLive ? 0.8 : 0.55)
    }

    private func head(_ isOpen: Bool) -> some View {
        CardRow(8) {
            CardNode(color: edge, breathes: turn.isLive).room(.leading, 1)
            CardText(turn.ask, 12.5, 17).foregroundStyle(look.high).lineLimit(2)
            CardLine(turn.note, 11, 16.5).foregroundStyle(turn.isLive ? look.med : look.ghost).fixedSize()
            CardLine(turn.time, 10.5, 15.75, font: .code)
                .foregroundStyle(look.ghost)
                .fixedSize()
                .frame(minWidth: 28 * scale, alignment: .trailing)
            Icon(.chevronRight, 12, scale: scale)
                .foregroundStyle(look.ghost)
                .rotationEffect(.degrees(isOpen ? 90 : 0))
                .moves(Motion.Easing.settle.animation(0.3), with: isOpen)
        }
        .room(.vertical, 4)
        .room(.leading, 2)
        .room(.trailing, 4)
        .frame(minHeight: 28 * scale)
    }

    private var kids: some View {
        Branches(below: 6) {
            if turn.hidden > 0 {
                CardLine("\(turn.hidden) earlier step\(turn.hidden == 1 ? "" : "s")", 11, 16.5)
                    .foregroundStyle(look.ghost)
                    .room(.vertical, 3)
                    .room(.horizontal, 2)
                    .allowsHitTesting(false)
            }
            ForEach(turn.items, id: \.id) { item in
                switch item {
                case .step(let step): StepView(session: session, step: step, map: map, opened: opened)
                case .reply(let reply): ReplyView(reply: reply, opened: opened)
                }
            }
            if let writes, !writes.isEmpty {
                CardText(writes, 12.5, 18.75)
                    .foregroundStyle(look.med)
                    .hangs()
            }
        }
        .room(.leading, 6)
    }
}

extension FleetItem {
    fileprivate var id: String {
        switch self {
        case .step(let step): "step \(step.id)"
        case .reply(let reply): "reply \(reply.id)"
        }
    }
}

// MARK: What hangs from a turn

/// What branches from a turn, or from the step that started a sub-agent.
private struct Branches<Content: View>: View {
    /// The room under what branches.
    let below: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    var body: some View {
        CardColumn(1) { content }
            .room(.top, 2)
            .room(.bottom, below)
            .room(.leading, 14)
            .background(alignment: .topLeading) {
                Rectangle()
                    .fill(look.theme.color.border.strong)
                    .frame(width: line)
                    // What hangs from its end has a line of its own there.
                    .padding(.bottom, 14 * scale)
                    .allowsHitTesting(false)
            }
    }
}

/// The line that a step or a reply hangs from its turn by.
private struct Elbow: Shape {
    let radius: CGFloat
    let line: CGFloat

    func path(in rect: CGRect) -> Path {
        let inside = rect.insetBy(dx: line / 2, dy: line / 2)
        let radius = max(0, radius - line / 2)
        return Path { path in
            path.move(to: CGPoint(x: inside.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: inside.minX, y: inside.maxY - radius))
            path.addQuadCurve(
                to: CGPoint(x: inside.minX + radius, y: inside.maxY),
                control: CGPoint(x: inside.minX, y: inside.maxY)
            )
            path.addLine(to: CGPoint(x: rect.maxX, y: inside.maxY))
        }
    }
}

private struct Hung: ViewModifier {
    let height: CGFloat
    let color: Color?

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    func body(content: Content) -> some View {
        content.background(alignment: .topLeading) {
            Elbow(radius: 7 * scale, line: line)
                .stroke(color ?? look.theme.color.border.strong, lineWidth: line)
                .frame(width: 10 * scale, height: height * scale)
                .offset(x: -14 * scale)
                .allowsHitTesting(false)
        }
    }
}

extension View {
    fileprivate func elbow(_ height: CGFloat, _ color: Color? = nil) -> some View {
        modifier(Hung(height: height, color: color))
    }

    /// Text that hangs from a turn.
    fileprivate func hangs() -> some View {
        room(.vertical, 4).room(.leading, 2).elbow(13).allowsHitTesting(false)
    }
}

/// What the agent said.
private struct ReplyView: View {
    let reply: FleetReply
    let opened: FleetCardLook

    @Environment(\.look) private var look

    var body: some View {
        let isWhole = opened.replies.contains(reply.id)
        VStack(alignment: .leading, spacing: 0) {
            CardText(reply.text, 12.5, 18.75)
                .foregroundStyle(look.med)
                .lineLimit(isWhole ? nil : 4)
                .allowsHitTesting(false)
            if reply.isLong {
                CardLink(isWhole ? "Less" : "More") { opened.replies.formSymmetricDifference([reply.id]) }
                    .room(.top, 2)
            }
        }
        .room(.vertical, 4)
        .room(.leading, 2)
        .elbow(13)
    }
}

// MARK: Steps

extension FleetStepKind {
    fileprivate var glyph: Glyph {
        switch self {
        case .read: .fileText
        case .edit: .pencil
        case .run: .terminalFrame
        case .search: .search
        case .web: .globe
        case .agent: .bot
        case .plan: .listChecks
        case .other: .wrench
        }
    }
}

/// The row of a step: its icon, what it did and to what.
private struct CallRow<End: View>: View {
    let kind: FleetStepKind
    let icon: CGFloat
    let verb: String
    let color: Color
    let target: String
    @ViewBuilder let end: End

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        CardRow(8) {
            Icon(kind.glyph, icon, scale: scale).foregroundStyle(look.dim)
            CardLine(verb, 13, 19.5, .medium).foregroundStyle(color).fixedSize()
            CardLine(target, 11.5, 17.25, font: .code)
                .foregroundStyle(look.dim)
                .frame(maxWidth: .infinity, alignment: .leading)
            end
        }
        .room(.horizontal, 6)
        .frame(height: 27.5 * scale)
    }
}

private struct StepView: View {
    let session: String
    let step: FleetStep
    let map: FleetMapModel
    let opened: FleetCardLook

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        let isOpen = opened.steps.contains(step.id)
        let hasFailed = step.standing == .failed
        VStack(alignment: .leading, spacing: 0) {
            Press("\(step.verb) \(step.target)", radius: 6 * scale) {
                opened.steps.formSymmetricDifference([step.id])
            } content: { isHovered in
                CallRow(
                    kind: step.kind, icon: 12, verb: step.verb, color: hasFailed ? FleetInk.red : look.med,
                    target: step.target
                ) { end }
                .background(box(6 * scale).fill(look.srf.opacity(isHovered ? 1 : 0)))
            }
            .accessibilityValue(isOpen ? "Open" : "Closed")
            CardUnfold(isOpen: isOpen) { came }
            if let helped = step.helped { HelpedView(helped: helped) }
        }
        .elbow(14, hasFailed ? FleetInk.red.opacity(0.55) : nil)
    }

    @ViewBuilder private var end: some View {
        switch step.standing {
        case .failed: CardLine("failed", 11, 16.5, font: .code).foregroundStyle(FleetInk.red).fixedSize()
        case .running: CardRunning()
        case .done: CardLine(step.time, 11, 16.5, font: .code).foregroundStyle(look.ghost).fixedSize()
        }
    }

    private var came: some View {
        OpenedPart(whole: step.whole) {
            switch map.core.came(sessionId: session, stepId: step.id) {
            case .changes(let hunks): HunksView(hunks: hunks)
            case .text(let text):
                CardScroll(most: 200, map: map) {
                    CardText(text, 11, 16.5, font: .code)
                        .foregroundStyle(look.med)
                        .room(.vertical, 7)
                        .room(.horizontal, 9)
                }
                .background(look.theme.color.surface.card)
                .clipShape(box(7 * scale))
            case nil: EmptyView()
            }
        }
    }
}

/// What a sub-agent did for its step.
private struct HelpedView: View {
    let helped: FleetHelped

    @Environment(\.look) private var look

    var body: some View {
        Branches(below: 2) {
            ForEach(Array(helped.calls.enumerated()), id: \.offset) { _, call in
                CallRow(kind: call.kind, icon: 11, verb: call.verb, color: look.med, target: call.target) {}
                    .elbow(14)
            }
            if !helped.summary.isEmpty {
                CardText(helped.summary, 12, 18).foregroundStyle(look.med).hangs()
            }
        }
        .room(.leading, 8)
        .allowsHitTesting(false)
    }
}

/// What shows under a step or a file that was opened.
private struct OpenedPart<Content: View>: View {
    let whole: String
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        CardColumn(5) {
            if !whole.isEmpty {
                CardText(whole, 11, 13, font: .code).foregroundStyle(look.med).allowsHitTesting(false)
            }
            content
        }
        .room(.top, 4)
        .room(.trailing, 6)
        .room(.bottom, 8)
        .room(.leading, 26)
    }
}

// MARK: Changes

private struct HunksView: View {
    let hunks: [FleetHunk]

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(hunks.enumerated()), id: \.offset) { _, hunk in
                HunkView(hunk: hunk).room(.bottom, 5)
            }
        }
        .allowsHitTesting(false)
    }
}

/// A place in a file that was changed.
private struct HunkView: View {
    /// More of a line doesn't fit on a card.
    private static let letters = 400

    let hunk: FleetHunk

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(hunk.removed.enumerated()), id: \.offset) { _, text in
                line("−", text, look.ghost)
            }
            ForEach(Array(hunk.added.enumerated()), id: \.offset) { _, text in
                line("+", text, look.high).background(look.high.opacity(0.06))
            }
            if hunk.more > 0 {
                CardLine("… \(hunk.more) more lines", 10.5, 16.275, font: .code)
                    .foregroundStyle(look.ghost)
                    .room(.horizontal, 7)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .boxed(6, .clear, line: look.line)
    }

    private func line(_ sign: String, _ text: String, _ color: Color) -> some View {
        let text = String(text.prefix(Self.letters)).replacingOccurrences(of: "\t", with: "    ")
        return HStack(spacing: 0) {
            CardLine(sign, 10.5, 16.275, font: .code)
                .foregroundStyle(look.ghost)
                .fixedSize()
                .frame(width: 12 * scale, alignment: .leading)
            CardLine(text, 10.5, 16.275, font: .code)
                .foregroundStyle(color)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .room(.horizontal, 7)
    }
}

/// The files it changed. One at a time is open.
struct FleetCardFiles: View {
    let work: FleetWork
    let map: FleetMapModel
    let opened: FleetCardLook

    var body: some View {
        CardGroup("Files", count: work.fileCount) {
            ForEach(work.files, id: \.path) { file in
                FileView(session: work.id, file: file, map: map, opened: opened)
            }
            let hidden = Int(work.fileCount) - work.files.count
            if hidden > 0 { CardMore("+\(hidden) more files") }
        }
    }
}

private struct FileView: View {
    let session: String
    let file: FleetFile
    let map: FleetMapModel
    let opened: FleetCardLook

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    var body: some View {
        let isOpen = opened.file == file.path
        VStack(alignment: .leading, spacing: 0) {
            Press(file.name, radius: 6 * scale, hint: file.path) {
                opened.file = isOpen ? nil : file.path
            } content: { isHovered in
                CardRow(8) {
                    Icon(.fileText, 12, scale: scale).foregroundStyle(look.dim)
                    CardLine(file.name, 11.5, 14, font: .code)
                        .foregroundStyle(look.med)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    CardChanges(lines: file.lines, size: 11, height: 13)
                }
                .room(.horizontal, 6)
                .frame(height: 22 * scale)
                .background(box(6 * scale).fill(look.srf.opacity(isOpen || isHovered ? 1 : 0)))
            }
            .accessibilityValue(isOpen ? "Open" : "Closed")
            CardUnfold(isOpen: isOpen) {
                OpenedPart(whole: file.path) {
                    HunksView(hunks: map.core.changes(sessionId: session, path: file.path))
                }
            }
        }
    }
}

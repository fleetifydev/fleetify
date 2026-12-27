import FleetifyCore
import SwiftUI

/// Everything of one session, in Fleet's panel (`AgentDetail`).
struct FleetSessionPageView: View {
    /// A small card is at least this wide, and the cards are this far apart and
    /// from the panel's edges.
    private static let least: CGFloat = 248
    private static let gap: CGFloat = 8
    private static let around: CGFloat = 10

    let app: AppModel
    let panel: FleetPanelModel
    let page: FleetSessionPage
    /// How wide the panel is within its borders.
    let room: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            PageHead(app: app, panel: panel, page: page, openChat: openChat)
            VStack(alignment: .leading, spacing: Self.gap) {
                about
                small
                if !page.tasks.isEmpty { TaskCard(tasks: page.tasks) }
                if let calls = page.calls { CallCard(calls: calls) }
                if !page.files.isEmpty { files }
                if !page.notes.isEmpty { notes }
                if !page.log.isEmpty {
                    PanelCard("Activity", String(page.log.count)) {
                        ForEach(page.log, id: \.id) { line in
                            LogLineView(line: line, isOpen: panel.unfolded.contains(line.id)) { panel.unfold(line.id) }
                        }
                    }
                }
            }
            .padding(Self.around)
        }
    }

    private func openChat() {
        let id = page.row.id
        panel.closePage()
        app.openChat(id)
    }

    private var about: some View {
        PanelCard {
            HStack(spacing: 8) {
                PanelMark(standing: page.row.standing, across: 12)
                if !page.row.tool.isEmpty { Logo(tool: page.row.tool, size: 12) }
                Line(page.row.title, 14.5, .semibold).foregroundStyle(look.high)
                Spacer(minLength: 0)
                PanelWord(row: page.row)
            }
            CodeText(page.facts).padding(.top, 8)
        }
    }

    // MARK: The small cards, as many beside each other as there is room for

    private var small: some View {
        let whole = room - 2 * Self.around
        let columns = max(1, Int((whole + Self.gap) / (Self.least + Self.gap)))
        let width = (whole - CGFloat(columns - 1) * Self.gap) / CGFloat(columns)
        let cards = Small.allCases.filter { $0 != .cost || page.spent != nil }
            .filter { $0 != .workspace || page.branch != nil }
        let rows = stride(from: 0, to: cards.count, by: columns).map { Array(cards[$0..<min($0 + columns, cards.count)]) }
        return ForEach(rows, id: \.self) { row in
            HStack(alignment: .top, spacing: Self.gap) {
                ForEach(row, id: \.self) { card($0).frame(width: width) }
            }
            // They are all as high as the highest.
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private enum Small: CaseIterable {
        case routing, security, cost, workspace
    }

    @ViewBuilder
    private func card(_ which: Small) -> some View {
        switch which {
        case .routing: routing
        case .security: limits
        case .cost: if let spent = page.spent { SpentCard(spent: spent) }
        case .workspace: if let branch = page.branch { workspace(branch) }
        }
    }

    private var routing: some View {
        PanelCard("Routing", page.isAuto ? "auto" : page.row.tool, isHigh: true) {
            HStack(spacing: 6) {
                if page.isAuto { Icon(.sparkles, 13).foregroundStyle(look.med) }
                // The gap is there without the word too.
                Line(page.isAuto ? "Auto →" : "", 13, .semibold).fixedSize()
                Line(page.row.model ?? "—", 12, .semibold, isCode: true)
            }
            .foregroundStyle(look.high)
        }
    }

    private var limits: some View {
        PanelCard("Security", isHigh: true) {
            Wrapped(gap: 6) {
                ForEach(page.limits, id: \.name) { limit in
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Line(limit.name.uppercased(), 8.5, spacing: 0.3 / 8.5).foregroundStyle(look.ghost)
                        Line(limit.text, 10.5).foregroundStyle(look.med)
                    }
                    .padding(.vertical, 4)
                    .padding(.horizontal, 9)
                    .onCard(radius: 6, look.srf, line: look.line)
                    .fixedSize()
                }
            }
        }
    }

    private func workspace(_ branch: FleetOwnBranch) -> some View {
        PanelCard("Workspace", isHigh: true) {
            Press(branch.name, radius: 0) { openChat() } content: { _ in
                HStack(spacing: 8) {
                    Icon(.gitBranch, 12).foregroundStyle(look.dim)
                    Line(branch.name, 11.5, isCode: true)
                        .foregroundStyle(look.med)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if branch.isResumable {
                        Line("resumable", 8.5)
                            .foregroundStyle(look.ghost)
                            .padding(.horizontal, 5)
                            .onCard(radius: 3, .clear, line: look.line)
                            .fixedSize()
                    }
                    Icon(.chevronRight, 12).foregroundStyle(look.ghost)
                }
            }
        }
    }

    // MARK: Its files and its memory

    private var files: some View {
        PanelCard("Files", String(page.files.count)) {
            ForEach(page.files, id: \.name) { file in
                Press(file.name, radius: 0) { openChat() } content: { _ in
                    HStack(spacing: 8) {
                        Line(file.name, 11, isCode: true)
                            .foregroundStyle(look.med)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Line(file.text, 11, isCode: true).foregroundStyle(look.ghost).fixedSize()
                        Icon(.chevronRight, 12).foregroundStyle(look.ghost)
                    }
                    .padding(.vertical, 4)
                }
            }
        }
    }

    private var notes: some View {
        PanelCard("Memory", String(page.notes.count)) {
            ForEach(Array(page.notes.enumerated()), id: \.offset) { nth, note in
                if nth > 0 { look.line.frame(height: 1) }
                VStack(alignment: .leading, spacing: 3) {
                    if !note.name.isEmpty {
                        Line(note.name.uppercased(), 9, .bold, spacing: 0.3 / 9).foregroundStyle(look.dim)
                    }
                    Paragraph(note.text, 12, leading: 1.5).foregroundStyle(look.med)
                }
                .padding(.vertical, 6)
            }
        }
    }
}

/// The way back, and what can be done with the session.
private struct PageHead: View {
    let app: AppModel
    let panel: FleetPanelModel
    let page: FleetSessionPage
    let openChat: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            Press("Fleet", radius: 0) { panel.closePage() } content: { _ in
                HStack(spacing: 5) {
                    Icon(.chevronLeft, 14)
                    Line("Fleet", 12, .medium)
                }
                .foregroundStyle(look.dim)
            }
            Spacer(minLength: 0)
            Press("Open chat", radius: 0) { openChat() } content: { _ in
                Line("Open chat", 11.5, .semibold).foregroundStyle(look.med)
            }
            if page.isRunning {
                let name = page.isStopping ? "Stopping…" : "Stop"
                Press(name, radius: 0) { panel.stop() } content: { _ in
                    Line(name, 11.5, .medium).foregroundStyle(look.dim)
                }
                .padding(.leading, 14)
            }
            delete.padding(.leading, 14)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
        .underlined(look)
    }

    private var delete: some View {
        let isUnderway = app.deleting.contains(page.row.id)
        let name = isUnderway ? "Deleting…" : "Delete"
        return Press(name, radius: 0, hint: "Delete this session", pointer: isUnderway ? .arrow : .hand) {
            if !isUnderway { app.delete(page.row.id) }
        } content: { isHovered in
            Line(name, 11.5, .medium).foregroundStyle(isHovered && !isUnderway ? FleetInk.red : look.dim)
        }
    }
}

// MARK: The cards

/// A card, with what it is about over what is in it.
private struct PanelCard<Content: View>: View {
    let name: String
    let count: String?
    /// It is as high as those beside it.
    let isHigh: Bool
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String = "", _ count: String? = nil, isHigh: Bool = false, @ViewBuilder content: () -> Content) {
        (self.name, self.count, self.isHigh) = (name, count, isHigh)
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !name.isEmpty {
                HStack(alignment: .firstTextBaseline, spacing: 0) {
                    Line(name.uppercased(), 9, .bold, spacing: 0.06).foregroundStyle(look.ghost)
                    Spacer(minLength: 0)
                    if let count { Line(count, 10, .semibold, isCode: true).foregroundStyle(look.med) }
                }
                .padding(.bottom, 10)
            }
            content
        }
        .frame(maxWidth: .infinity, maxHeight: isHigh ? .infinity : nil, alignment: .topLeading)
        .padding(.vertical, 12)
        .padding(.horizontal, 13)
        .onCard(radius: 8, look.srf, line: look.line)
    }
}

/// Small figures, on as many lines as they take.
private struct CodeText: View {
    let text: Text

    @Environment(\.look) private var look

    init(_ text: String) { self.text = Text(verbatim: text) }

    init(_ text: Text) { self.text = text }

    var body: some View {
        text
            .font(.code(10.5))
            .foregroundStyle(look.dim)
            .lineSpacing(10.5 * (Typography.Body.leading - CardFont.code.natural))
            .padding(.vertical, 10.5 * (Typography.Body.leading - CardFont.code.natural) / 2)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// A bar that is filled to a `share` of it.
private struct ShareBar: View {
    let height: CGFloat
    let radius: CGFloat
    let share: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        look.srf
            .overlay {
                GeometryReader { bar in look.med.frame(width: bar.size.width * share) }
            }
            .frame(height: height)
            .clipShape(box(radius))
            .accessibilityHidden(true)
    }
}

private struct SpentCard: View {
    let spent: FleetSpent

    @Environment(\.look) private var look

    var body: some View {
        PanelCard("Cost", spent.cost, isHigh: true) {
            if let share = spent.ofBudget {
                ShareBar(height: 6, radius: 3, share: share).padding(.bottom, 8)
            }
            CodeText(used)
            if let reused = spent.reused {
                HStack(spacing: 0) {
                    Line("cache reused ", 11)
                    Line(reused, 11, .semibold).foregroundStyle(FleetInk.green)
                    Line(" tokens", 11)
                }
                .foregroundStyle(look.med)
                .padding(.top, 8)
                .accessibilityElement(children: .combine)
            }
        }
    }

    private var used: Text {
        let dot = Text(verbatim: "· ").foregroundStyle(look.theme.color.border.strong)
        let (input, output) = (strong(spent.input), strong(spent.output))
        let cached = strong("\(spent.cached)%")
        return Text("\(input) in \(dot)\(output) out \(dot)\(cached) from cache")
    }

    private func strong(_ text: String) -> Text {
        Text(verbatim: text).fontWeight(.semibold).foregroundStyle(look.med)
    }
}

/// What the agent works through.
private struct TaskCard: View {
    let tasks: [FleetTask]

    @Environment(\.look) private var look

    var body: some View {
        let done = tasks.count(where: \.isDone)
        PanelCard("Tasks", "\(done)/\(tasks.count)") {
            ShareBar(height: 3, radius: 2, share: (CGFloat(done) / CGFloat(tasks.count) * 100).rounded() / 100)
                .padding(.bottom, 10)
            ForEach(Array(tasks.enumerated()), id: \.offset) { _, task in
                HStack(alignment: .top, spacing: 9) {
                    sign(task).padding(.top, 1)
                    text(task)
                }
                .padding(.vertical, 2.5)
                .accessibilityElement(children: .combine)
                .accessibilityValue(task.isDone ? "Done" : task.isOn ? "In progress" : "To do")
            }
        }
    }

    private func text(_ task: FleetTask) -> some View {
        Paragraph(task.text, 12.5, struck: task.isDone ? look.ghost : nil)
            .foregroundStyle(task.isDone ? look.dim : task.isOn ? look.high : look.med)
    }

    private func sign(_ task: FleetTask) -> some View {
        ZStack {
            if task.isDone {
                box(4).fill(look.med)
                Icon(.check, 9, stroke: 3).foregroundStyle(look.theme.color.surface.page)
            } else {
                box(4).strokeBorder(look.ghost, lineWidth: 1.5)
                if task.isOn { Circle().fill(look.high).frame(width: 5, height: 5) }
            }
        }
        .frame(width: 14, height: 14)
    }
}

/// How often it called its tools.
private struct CallCard: View {
    let calls: FleetCalls

    @Environment(\.look) private var look

    var body: some View {
        PanelCard("Tool calls", String(calls.all)) {
            HStack(spacing: 8) {
                tool(.eye, calls.read, "READ")
                tool(.pencil, calls.edit, "EDIT")
                tool(.terminal, calls.shell, "BASH")
                tool(.globe, calls.web, "WEB")
            }
        }
    }

    private func tool(_ icon: Glyph, _ count: UInt64, _ name: String) -> some View {
        VStack(spacing: 0) {
            Icon(icon, 12).foregroundStyle(look.dim).frame(maxWidth: .infinity, alignment: .leading)
            Line(String(count), 15, .semibold).foregroundStyle(look.high).padding(.top, 5)
            Line(name, 7.5, .semibold, spacing: 0.3 / 7.5).foregroundStyle(look.dim).padding(.top, 1)
        }
        .padding(.vertical, 9)
        .padding(.horizontal, 6)
        .onCard(radius: 7, .clear, line: look.line)
        .accessibilityElement(children: .combine)
    }
}

// MARK: What it did

private struct LogLineView: View {
    let line: FleetLogLine
    let isOpen: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if line.output.isEmpty {
                row
            } else {
                Press(line.text, radius: 0) { turn() } content: { _ in row }
                if isOpen { output }
            }
        }
    }

    private var row: some View {
        let isCommand = line.kind == .command
        return HStack(alignment: .firstTextBaseline, spacing: 9) {
            Line(line.at, 10, isCode: true)
                .monospacedDigit()
                .foregroundStyle(look.ghost)
                .frame(width: 38, alignment: .leading)
            Icon(icon, 12)
                .foregroundStyle(look.dim)
                // On the web its lower edge stands a point under the line.
                .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 1 }
            Line(line.text, isCommand ? 11 : 11.5, isCode: isCommand)
                .foregroundStyle(look.dim)
                .frame(maxWidth: .infinity, alignment: .leading)
            if !line.output.isEmpty {
                Icon(.chevronRight, 12)
                    .foregroundStyle(look.ghost)
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
                    .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
            }
        }
        .padding(.vertical, 4)
    }

    private var icon: Glyph {
        switch line.kind {
        case .edit: .pencil
        case .read: .eye
        case .command: .terminal
        case .fetch: .globe
        case .error: .circleAlert
        case .question: .circleHelp
        case .server: .server
        case .other: .sparkles
        }
    }

    private var output: some View {
        let more = 10 * (Typography.Body.leading - CardFont.code.natural)
        return AtMost(height: 180) {
            Text(verbatim: line.output)
                .font(.code(10))
                .foregroundStyle(look.med)
                .lineSpacing(more)
                .padding(.vertical, 8 + more / 2)
                .padding(.horizontal, 10)
        }
        .onCard(radius: 6, look.srf, line: look.line)
        .padding(.top, 1)
        .padding(.bottom, 7)
        .padding(.leading, 38)
    }
}

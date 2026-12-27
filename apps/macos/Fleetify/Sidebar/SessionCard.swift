import FleetifyCore
import SwiftUI

/// What a session's row has no room for (`session-preview-card.tsx`), beside it
/// while the pointer rests there.
struct SessionCard: View {
    let model: AppModel
    let id: String
    let window: CGSize

    @State private var changes: FolderChanges?
    @State private var height: CGFloat = 0
    @Environment(\.look) private var look

    var body: some View {
        if let row = model.list.row(id), let facts = model.sessions.facts(sessionId: id) {
            let beside = model.rows.cardBeside
            let used = model.core.sessionUsed(sessionId: id, isWhole: true)
            VStack(alignment: .leading, spacing: 10) {
                head(row, facts)
                VStack(alignment: .leading, spacing: 0) {
                    Rectangle().fill(look.ink(0.12)).frame(height: 0.5).padding(.bottom, 10)
                    lines(facts, used)
                }
                if let used, !used.bars.isEmpty { UsedChart(used: used) }
            }
            .padding(EdgeInsets(top: 12, leading: 14, bottom: 11, trailing: 14))
            .frame(width: 280)
            .float(look)
            .onHover { isOver in
                if isOver { model.rows.keepCard() } else { model.rows.closeCardSoon() }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            .comesIn(Motion.Easing.settle.animation(0.14), from: CGSize(width: -3, height: 0))
            .offset(
                x: min(beside.maxX + 10, window.width - 280 - 5),
                y: max(5, min(beside.minY, window.height - height - 5))
            )
            .task(id: facts.folder) { await follow(facts.folder) }
        }
    }

    /// Asks git about the session's folder for as long as the card shows.
    private func follow(_ folder: String?) async {
        guard let folder else { return }
        while !Task.isCancelled {
            let now = await model.core.changesIn(folder: folder)
            if now != changes { changes = now }
            try? await Task.sleep(for: .milliseconds(500))
        }
    }

    private func head(_ row: SessionRow, _ facts: SessionFacts) -> some View {
        let (word, color) =
            switch row.state {
            case .waiting: ("Your turn", look.high)
            case .running, .starting: ("Working", look.med)
            case .error: ("Failed", look.med)
            case .idle: ("Idle", look.med)
            }
        return HStack(alignment: .top, spacing: 10) {
            Logo(tool: row.tool, size: 16).foregroundStyle(look.high).padding(.top, 1)
            VStack(alignment: .leading, spacing: 3) {
                Words(facts.title, 13.5, .semibold)
                    .foregroundStyle(look.high)
                    .frame(height: 13.5 * Typography.Body.leading)
                HStack(spacing: 6) {
                    if word == "Working" { Spinner(size: 10, stroke: 1.8, color: look.med).fixedSize() }
                    Words(word, 12, .medium).foregroundStyle(color).fixedSize()
                    if let detail = detailOf(row: row) {
                        Words(detail, 12).foregroundStyle(look.dim)
                    }
                }
                .frame(height: 12 * Typography.Body.leading)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func lines(_ facts: SessionFacts, _ used: SessionUsed?) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            if !facts.project.isEmpty {
                line("Folder") { code(facts.project) }
            }
            if let branch = changes?.branch ?? facts.branch {
                line("Branch") { code(branch) }
            }
            if let model = facts.model {
                line("Model") { Words(model, 12).foregroundStyle(look.med) }
            }
            if let changes, changes.plus > 0 || changes.minus > 0 {
                line("Changes") {
                    HStack(spacing: 6) {
                        code("+\(changes.plus)", rgb(0x4cc38a))
                        code("-\(changes.minus)", rgb(0xe5735f))
                    }
                }
            }
            if let used, used.bars.isEmpty, let says = used.line {
                line("Usage") { Words(says, 12).foregroundStyle(look.med) }
            }
        }
    }

    private func line(_ name: String, @ViewBuilder _ value: () -> some View) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Words(name, 12).foregroundStyle(look.ghost).frame(width: 62, alignment: .leading)
            value()
        }
        .frame(height: 12 * Typography.Body.leading)
    }

    private func code(_ text: String, _ color: Color? = nil) -> some View {
        Text(verbatim: text)
            .font(.code(11.5))
            .foregroundStyle(color ?? look.med)
            .lineLimit(1)
            .truncationMode(.tail)
    }
}

/// How much each of the last replies took, and all of them.
private struct UsedChart: View {
    let used: SessionUsed

    @Environment(\.look) private var look

    var body: some View {
        let count = used.bars.count
        let wide = min(18, (252 - 3 * CGFloat(count - 1)) / CGFloat(count))
        VStack(alignment: .leading, spacing: 6) {
            Rectangle().fill(look.ink(0.12)).frame(height: 0.5).padding(.bottom, 4)
            HStack(alignment: .bottom, spacing: 3) {
                ForEach(Array(used.bars.enumerated()), id: \.offset) { nth, part in
                    box(min(2.5, wide / 2))
                        .fill(look.ink(nth == count - 1 ? 0.6 : 0.22))
                        .frame(width: wide, height: max(2, CGFloat(part) * 32))
                }
            }
            .frame(height: 34, alignment: .bottom)
            .accessibilityHidden(true)
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Line(used.tokens, 12, .medium).monospacedDigit().foregroundStyle(look.high).fixedSize()
                Spacer(minLength: 0)
                Line(used.replies + (used.amount.map { " · \($0)" } ?? ""), 12).foregroundStyle(look.dim)
            }
        }
    }
}

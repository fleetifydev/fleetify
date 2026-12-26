import FleetifyCore
import SwiftUI

/// The detail rows of a card on Fleet's map, in a text of this `size`.
struct FaceRows: View {
    let rows: [FleetRow]
    let size: CGFloat

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { RowView(row: $1, size: size) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct RowView: View {
    let row: FleetRow
    let size: CGFloat

    @Environment(\.look) private var look

    /// The size of the whole card's text.
    private var em: CGFloat { size / 0.8 }

    var body: some View {
        HStack(spacing: 0.8 * size) {
            if let label = row.label {
                FaceText(label, size, em: em)
                    .foregroundStyle(nameColor)
                    .frame(width: 5.4 * size, alignment: .leading)
            }
            if let graphic = row.graphic { GraphicView(graphic: graphic, size: size) }
            if !row.value.isEmpty {
                FaceText(row.value, size, em: em)
                    .foregroundStyle(row.tone == .warning ? FleetInk.amber : look.low)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let note = row.note {
                NoteView(note: note, size: size, em: em)
                    .frame(maxWidth: row.value.isEmpty ? .infinity : nil, alignment: .trailing)
                    .layoutPriority(1)
            }
        }
        .frame(height: 1.4 * size)
    }

    private var nameColor: Color {
        switch row.tone {
        case .plain: look.dim
        case .warning: FleetInk.amber
        case .failed: FleetInk.red
        }
    }
}

/// What a row ends on.
private struct NoteView: View {
    let note: FleetNote
    let size: CGFloat
    let em: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        switch note {
        case .plain(let text): FaceText(text, size, em: em, isTabular: true).foregroundStyle(look.dim).fixedSize()
        case .bad(let text): FaceText(text, size, em: em, isTabular: true).foregroundStyle(FleetInk.red).fixedSize()
        case .lines(let lines): FaceLines(lines: lines, size: size, em: em)
        }
    }
}

// MARK: What a row draws before its value

private struct GraphicView: View {
    let graphic: FleetGraphic
    /// The size of the text beside it.
    let size: CGFloat

    @Environment(\.look) private var look

    private var track: Color { look.theme.color.border.strong }

    var body: some View {
        switch graphic {
        case .plan(let steps):
            HStack(spacing: 0.2 * size) {
                ForEach(Array(steps.enumerated()), id: \.offset) { _, step in
                    bar(0.85 * size, color(of: step))
                }
            }
        case .share(let done):
            bar(8 * size, track).overlay(alignment: .leading) { bar(8 * size * done, look.low) }
        case .pace(let at, let usual, let isOver):
            pace(at: at, usual: usual, color: isOver ? FleetInk.amber : look.low)
        case .ticks(let ticks):
            strip(ticks.map(mark(of:)), width: 0.22, height: 0.8, radius: 0.11)
                // As many of them as there is room for, from the first on.
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                .clipped()
        case .turns(let turns):
            let last = turns.count - 1
            let bars = turns.enumerated().map {
                (height: CGFloat($1.height), color: color(of: $1.end, isLast: $0 == last))
            }
            strip(bars, width: 0.3, height: 0.9, radius: 0.08)
        }
    }

    private func bar(_ width: CGFloat, _ color: Color) -> some View {
        box(1).fill(color).frame(width: width, height: 0.34 * size)
    }

    private func color(of step: FleetPlanStep) -> Color {
        switch step {
        case .open: track
        case .now: look.dim
        case .done: look.low
        }
    }

    private func pace(at: Double, usual: Double, color: Color) -> some View {
        GeometryReader { place in
            let width = place.size.width
            box(1).fill(track)
            box(1).fill(color).frame(width: width * at)
            // The usual one's mark reaches out of the bar.
            Rectangle()
                .fill(look.med)
                .frame(width: 1, height: 0.7 * size)
                .offset(x: width * usual, y: -0.18 * size)
        }
        .frame(minWidth: 2.5 * size, idealWidth: 8 * size, maxWidth: 8 * size)
        .frame(height: 0.34 * size)
    }

    /// Bars beside each other that stand on one line. All sizes are parts of the
    /// text's, but a bar's height, which is one of the highest's.
    private func strip(_ bars: [(height: CGFloat, color: Color)], width: CGFloat, height: CGFloat, radius: CGFloat)
        -> some View
    {
        HStack(alignment: .bottom, spacing: 0.17 * size) {
            ForEach(Array(bars.enumerated()), id: \.offset) { _, bar in
                box(radius * size)
                    .fill(bar.color)
                    .frame(width: width * size, height: bar.height * height * size)
            }
        }
        .frame(height: height * size, alignment: .bottom)
    }

    private func mark(of tick: FleetTick) -> (height: CGFloat, color: Color) {
        switch tick {
        case .edit: (1, FleetInk.green)
        case .run: (0.75, look.ghost)
        case .read: (0.5, look.ghost)
        case .failed: (1, FleetInk.red)
        case .liveEdit: (1, look.high)
        case .liveRun: (0.75, look.high)
        case .liveRead: (0.5, look.high)
        }
    }

    private func color(of end: FleetTurnEnd, isLast: Bool) -> Color {
        switch end {
        case .failed: FleetInk.red
        case .stopped: track
        case .well: isLast ? look.low : look.dim
        }
    }
}

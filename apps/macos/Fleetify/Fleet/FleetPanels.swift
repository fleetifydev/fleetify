import FleetifyCore
import SwiftUI

/// What opens at the right of Fleet's map: the activity feed, and over it the
/// sheet of keys.
struct FleetPanels: View {
    let map: FleetMapModel

    var body: some View {
        ZStack(alignment: .topTrailing) {
            if let feed = map.feed {
                FleetFeedView(lines: feed, map: map)
                    .liesOver(map, as: .feed)
                    .padding(.bottom, map.talk.room)
            }
            if let keys = map.keys {
                FleetKeysView(rows: keys, map: map)
                    .liesOver(map, as: .keys)
            }
        }
        .padding(.top, 12)
        .padding(.trailing, 14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
    }
}

/// How both come in.
private let unfolds = TokenCurve(x1: 0.2, y1: 0.7, x2: 0.2, y2: 1)

/// The button that closes one of them.
private struct CloseButton: View {
    let close: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("Close", radius: 6, action: close) { isHovered in
            Icon(.x, 12)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 22, height: 22)
                .background(box(6).fill(isHovered ? look.srf2 : .clear))
        }
    }
}

// MARK: The activity feed

/// What happened across the fleet, newest first (`ActivityPanel` in
/// `fleet/fleet-tools.tsx`).
private struct FleetFeedView: View {
    let lines: [FleetFeedLine]
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            header
            look.line.frame(height: 1)
            ThinScroll {
                VStack(spacing: 0) {
                    if lines.isEmpty {
                        Words("Nothing yet", 12)
                            .foregroundStyle(look.dim)
                            .padding(.vertical, 24)
                            .frame(maxWidth: .infinity)
                    }
                    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                        FeedRow(line: line) { map.goTo(line.sessionId) }
                    }
                }
                .padding(4)
            }
            .frame(maxHeight: .infinity)
            look.line.frame(height: 1)
            HStack(spacing: 6) {
                Icon(.cornerDownLeft, 10)
                Words("Click a line to go to its agent", 10.5)
            }
            .foregroundStyle(look.ghost)
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: 27)
        }
        .frame(width: 298)
        // As the palette, it covers what today's blurs.
        .onCard(radius: 12, look.theme.color.surface.sidebar, line: look.theme.color.border.strong)
        .contentShape(box(12))
        .shadows([TokenShadow(.black.opacity(0.7), y: 18, blur: 44, spread: -20)], radius: 12)
        .pointer(.arrow)
        .comesIn(unfolds.animation(0.22), from: CGSize(width: 10, height: 0))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Activity")
    }

    private var header: some View {
        HStack(spacing: 7) {
            Icon(.activity, 13)
            Words("Activity", 12, .semibold)
            Words("L", 10, .semibold)
                .foregroundStyle(look.dim)
                .padding(.horizontal, 4)
                .frame(minWidth: 14, minHeight: 14, maxHeight: 14)
                .onCard(radius: 4, look.srf, line: look.theme.color.border.strong)
                .accessibilityHidden(true)
            Spacer(minLength: 0)
            CloseButton { map.toggleFeed() }
        }
        .foregroundStyle(look.high)
        .padding(.leading, 12)
        .padding(.trailing, 8)
        .frame(height: 37)
    }
}

private struct FeedRow: View {
    let line: FleetFeedLine
    let go: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press("\(line.title) \(line.text)", radius: 7, action: go) { isHovered in
            HStack(alignment: .top, spacing: 9) {
                sign.frame(width: 12, height: 17)
                Text(words)
                    .font(.geist(13))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(verbatim: line.when)
                    .font(.code(10.5))
                    .foregroundStyle(look.ghost)
                    .fixedSize()
                    .frame(height: 17)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background(box(7).fill(isHovered ? look.srf : .clear))
        }
    }

    private var words: AttributedString {
        var title = AttributedString(line.title)
        title.font = .geist(13, .semibold)
        title.foregroundColor = look.med
        var text = AttributedString(" " + line.text)
        text.foregroundColor =
            switch line.kind {
            case .needs: FleetInk.amber
            case .failed: FleetInk.red
            case .done, .step, .started: look.dim
            }
        return title + text
    }

    @ViewBuilder private var sign: some View {
        switch line.kind {
        case .needs: Circle().fill(FleetInk.amber).frame(width: 6, height: 6)
        case .failed: Circle().fill(FleetInk.red).frame(width: 6, height: 6)
        case .step: Circle().fill(look.ghost).frame(width: 4, height: 4)
        case .done: Icon(.check, 11, stroke: 2.6).foregroundStyle(FleetInk.green)
        case .started: Icon(.arrowUp, 11, stroke: 2.4).foregroundStyle(look.ghost)
        }
    }
}

// MARK: The sheet of keys

/// The map's keys (`.fr-help` in `fleet/fleet-roots.tsx`), as far as they do
/// something in this app.
private struct FleetKeysView: View {
    let rows: [FleetKeyRow]
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 7) {
                Icon(.keyboard, 13)
                Words("Shortcuts", 12, .semibold)
                Spacer(minLength: 0)
                CloseButton { map.toggleKeys() }
            }
            .foregroundStyle(look.high)
            .padding(.bottom, 6)
            ForEach(rows, id: \.keys) { row in
                HStack(spacing: 10) {
                    Text(verbatim: row.keys)
                        .font(.code(10.5))
                        .foregroundStyle(look.high)
                        .padding(.horizontal, 6)
                        .frame(minWidth: 62, minHeight: 16, maxHeight: 16)
                        .background(box(5).fill(look.srf))
                        .fixedSize()
                    Words(row.does, 12).foregroundStyle(look.med)
                }
                .frame(height: 25)
                .accessibilityElement(children: .combine)
            }
            look.line
                .frame(height: 1)
                .padding(.top, 8)
            Paragraph(fleetPointerHints(), 11, leading: 16 / 11)
                .foregroundStyle(look.dim)
                .padding(.top, 8)
        }
        .padding(EdgeInsets(top: 8, leading: 10, bottom: 10, trailing: 10))
        .frame(width: 378, alignment: .leading)
        .onCard(radius: 12, look.theme.color.surface.sidebar, line: look.theme.color.border.strong)
        .contentShape(box(12))
        .shadows([TokenShadow(.black.opacity(0.7), y: 18, blur: 44, spread: -18)], radius: 12)
        .pointer(.arrow)
        .comesIn(unfolds.animation(0.16), scale: 0.96, anchor: .topTrailing)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Shortcuts")
    }
}

// MARK: Over the map

/// What lies over the map where the pointer and the wheel don't reach it.
enum FleetCover {
    case island, feed, keys, composer, peek, question, plan
}

extension View {
    /// Tells the map where this lies over it, for as long as it is there.
    func liesOver(_ map: FleetMapModel, as cover: FleetCover) -> some View {
        onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { map.covers[cover] = $0 }
            .onDisappear { map.covers[cover] = nil }
    }
}

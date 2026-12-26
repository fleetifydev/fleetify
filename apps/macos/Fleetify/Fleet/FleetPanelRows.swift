import FleetifyCore
import SwiftUI

// MARK: The top of the panel

/// How many agents there are and what they used.
struct PanelFigures: View {
    let figures: FleetFigures

    var body: some View {
        Wrapped(gap: 18) {
            Figure(value: String(figures.agents), name: "Agents")
            Figure(value: String(figures.active), name: "Active", color: figures.active > 0 ? FleetInk.green : nil)
            Figure(value: String(figures.idle), name: "Idle")
            Figure(value: String(figures.pending), name: "Pending", color: figures.pending > 0 ? FleetInk.amber : nil)
            Figure(value: figures.spent, name: "Spent")
            Figure(value: figures.tokens, name: "Tokens")
        }
    }

    private struct Figure: View {
        let value: String
        let name: String
        var color: Color?

        @Environment(\.look) private var look

        var body: some View {
            VStack(alignment: .leading, spacing: 2) {
                Line(value, 22, .bold, spacing: -0.025, leading: 1)
                    .monospacedDigit()
                    .foregroundStyle(color ?? look.high)
                Line(name.uppercased(), 9, .semibold, spacing: 0.08).foregroundStyle(look.ghost)
            }
            .fixedSize()
            .accessibilityElement(children: .combine)
        }
    }
}

/// Something to do to all sessions.
struct PanelAct: View {
    let name: String
    let icon: Glyph
    var isUrgent = false
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, _ icon: Glyph, isUrgent: Bool = false, action: @escaping @MainActor () -> Void) {
        (self.name, self.icon, self.isUrgent, self.action) = (name, icon, isUrgent, action)
    }

    var body: some View {
        Press(name, radius: 5) { action() } content: { isHovered in
            HStack(spacing: 5) {
                Icon(icon, 10, stroke: 2.2)
                Line(name, 11, .semibold)
            }
            .foregroundStyle(isUrgent ? FleetInk.red : isHovered ? look.high : look.med)
            .padding(.vertical, 4)
            .padding(.horizontal, 9)
            .onCard(
                radius: 5, look.srf.opacity(isHovered ? 1 : 0),
                line: isHovered ? look.theme.color.border.strong : look.line
            )
            .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
        }
        .fixedSize()
    }
}

/// What may need a look.
struct PanelRemarks: View {
    let remarks: [FleetRemark]
    let follow: @MainActor (FleetRemarkAbout) -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            PanelCapitals("Observations")
            VStack(spacing: 4) {
                ForEach(Array(remarks.enumerated()), id: \.offset) { _, remark in
                    if remark.about == .shared {
                        row(remark, isHovered: false)
                    } else {
                        Press(remark.text, radius: 5) { follow(remark.about) } content: { row(remark, isHovered: $0) }
                    }
                }
            }
        }
        .panelPart(look, below: 12)
    }

    private func row(_ remark: FleetRemark, isHovered: Bool) -> some View {
        let color = remark.about == .shared ? FleetInk.blue : FleetInk.amber
        return HStack(spacing: 8) {
            Icon(remark.about == .shared ? .sparkles : .circleAlert, 11, stroke: 2.2).foregroundStyle(color)
            Paragraph(remark.text, 11.5, leading: 1.35)
                .lineLimit(2)
                .foregroundStyle(look.med)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let leads = leads(remark.about) {
                HStack(spacing: 3) {
                    Line(leads, 10.5, .semibold)
                    Icon(.arrowRight, 9, stroke: 2.4)
                }
                .foregroundStyle(look.low)
                .fixedSize()
            }
        }
        // Its edge is two points wide at the left, in a colour of its own.
        .padding(.vertical, 7)
        .padding(.leading, 10)
        .padding(.trailing, 9)
        .background {
            box(5)
                .fill(look.srf.opacity(isHovered ? 1 : 0))
                .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
        }
        .overlay {
            box(5).strokeBorder(look.line, lineWidth: 1).mask { Rectangle().padding(.leading, 2) }
        }
        .overlay(alignment: .leading) { color.frame(width: 2) }
        .clipShape(box(5))
    }

    private func leads(_ about: FleetRemarkAbout) -> String? {
        switch about {
        case .untouched: "Review"
        case .waiting: "Jump in"
        case .shared: nil
        }
    }
}

/// What the routers do.
struct PanelRouter: View {
    let lines: [FleetRouterLine]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            PanelHeading("Router", icon: .gitBranch)
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Line(line.label, 10, spacing: 0.02, leading: 1.6)
                        .foregroundStyle(look.ghost)
                        .frame(width: 62, alignment: .leading)
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Line(line.text, 11, leading: 1.6).foregroundStyle(look.low)
                        if line.fellBack {
                            Line("fallback", 9, .semibold)
                                .foregroundStyle(FleetInk.amber)
                                .padding(.horizontal, 5)
                                .background(box(4).fill(FleetInk.amber.opacity(0.12)))
                                .fixedSize()
                        }
                    }
                }
                .frame(height: 17.6)
                .padding(.vertical, 2)
                .padding(.horizontal, 14)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.bottom, 6)
    }
}

// MARK: The sessions

/// A session, which opens its page.
struct PanelSession: View {
    /// The most of a title that shows.
    private static let title: CGFloat = 150

    let row: FleetPanelRow
    let open: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let waits = row.standing == .waiting
        Press(row.title, radius: 0) { open() } content: { isHovered in
            VStack(alignment: .leading, spacing: 4) {
                first
                second
            }
            .padding(.vertical, 12)
            .padding(.horizontal, 16)
            .underlined(look)
            .background {
                (waits ? FleetInk.amber.opacity(0.05) : look.srf.opacity(isHovered ? 1 : 0))
                    .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            }
            .overlay(alignment: .leading) {
                if waits { Capsule().fill(FleetInk.amber).frame(width: 2).padding(.vertical, 12) }
            }
        }
    }

    private var first: some View {
        HStack(spacing: 8) {
            PanelMark(standing: row.standing, across: 11)
            if !row.tool.isEmpty { Logo(tool: row.tool, size: 11) }
            Line(row.title, 13.5, .semibold)
                .foregroundStyle(look.high)
                .modifier(AsWideAs(most: Self.title))
            if row.isFleets { PanelBadge("FLEET") }
            switch row.place {
            case .terminal: PanelBadge("TERMINAL", icon: .terminalFrame)
            case .background:
                PanelBadge("BG", icon: .moon)
                    .help("Backgrounded Claude Code CLI session — auto-surfaced from `/background`")
            case nil: EmptyView()
            }
            Spacer(minLength: 0)
            VStack(alignment: .trailing, spacing: 2) {
                PanelWord(row: row)
                Line(row.cost, 12, .semibold, isCode: true).monospacedDigit().foregroundStyle(look.med)
            }
            .fixedSize()
            Icon(.chevronRight, 14).foregroundStyle(look.ghost)
        }
    }

    private var second: some View {
        HStack(spacing: 6) {
            ForEach(Array(told.enumerated()), id: \.offset) { nth, one in
                if nth > 0 { fact("·", look.theme.color.border.strong) }
                fact(one.text, one.color)
            }
            Spacer(minLength: 0)
            fact(row.ago, look.ghost)
        }
        .padding(.leading, 19)
        .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        .clipped()
    }

    private var told: [(text: String, color: Color)] {
        var told: [(text: String, color: Color)] = []
        if let project = row.project { told.append((project, look.ghost)) }
        if let model = row.model { told.append((model, look.dim)) }
        if row.messages > 0 { told.append(("\(row.messages) msg", look.ghost)) }
        return told
    }

    private func fact(_ text: String, _ color: Color) -> some View {
        Line(text, 10.5, isCode: true).foregroundStyle(color).fixedSize()
    }
}

/// Where a session is, or that it is Fleet's.
private struct PanelBadge: View {
    let name: String
    let icon: Glyph?

    @Environment(\.look) private var look

    init(_ name: String, icon: Glyph? = nil) { (self.name, self.icon) = (name, icon) }

    var body: some View {
        HStack(spacing: 3) {
            if let icon { Icon(icon, 9, stroke: 2.5) }
            Line(name, 9, .bold, spacing: 0.06)
        }
        .foregroundStyle(look.med)
        .padding(.vertical, 2)
        .padding(.horizontal, 6)
        .onCard(radius: 4, look.ink(0.07), line: look.line)
        .fixedSize()
    }
}

/// What the sessions did last.
struct PanelNews: View {
    /// The most of a session's title that shows.
    private static let title: CGFloat = 70

    let news: [FleetNews]

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            ForEach(news, id: \.id) { one in
                HStack(spacing: 7) {
                    Line(one.ago, 10, isCode: true, leading: 1.4)
                        .monospacedDigit()
                        .foregroundStyle(look.ghost)
                        .fixedSize()
                        .frame(minWidth: 28, alignment: .leading)
                    Line(one.title, 10.5, .semibold, leading: 1.4)
                        .foregroundStyle(look.low)
                        .modifier(AsWideAs(most: Self.title))
                        .layoutPriority(1)
                    Line(one.verb, 10, .semibold, isCode: true, leading: 1.4)
                        .foregroundStyle(one.failed ? FleetInk.red : look.med)
                        .fixedSize()
                    Line(one.what, 10.5, isCode: one.isCommand, leading: 1.4)
                        .foregroundStyle(look.dim)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .padding(.vertical, 3)
                .padding(.horizontal, 4)
                .accessibilityElement(children: .combine)
            }
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 10)
    }
}

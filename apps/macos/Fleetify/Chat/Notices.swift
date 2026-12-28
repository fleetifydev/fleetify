import FleetifyCore
import SwiftUI

/// What the app itself says in a chat (`message/resource-cards.tsx`).
private struct NoticeCard<Content: View>: View {
    let beside: CGFloat
    let above: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, beside)
            .padding(.vertical, above)
            .onCard(radius: 10, look.theme.color.surface.card, line: look.theme.color.border.control)
    }
}

struct InfoCard: View {
    let isWarning: Bool
    let title: String
    let message: String

    @Environment(\.look) private var look

    var body: some View {
        NoticeCard(beside: 14, above: 10) {
            HStack(spacing: 6) {
                Icon(.triangleAlert, 12).foregroundStyle(isWarning ? rgb(0xeab308) : rgb(0x3b82f6))
                Line(title, Typography.Size.s12, .semibold).foregroundStyle(look.high)
            }
            .padding(.bottom, 4)
            RichText(
                content: RichContent(message, Typography.Size.s12, TextLook(color: look.theme.color.text.muted)),
                isOnSurface: true
            )
        }
    }
}

struct ModeLine: View {
    let mode: String
    let note: String?

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Icon(.check, 15, stroke: 2.25).foregroundStyle(look.low).padding(.top, 2)
            RichText(content: RichContent(runs: runs, size: Typography.Size.s13, leading: 1.55))
        }
    }

    private var runs: [TextRun] {
        let plain = TextLook(color: look.med)
        var runs = [
            TextRun(text: "Session mode switched to ", look: plain),
            TextRun(text: mode, look: TextLook(color: look.high, weight: .semibold)),
            TextRun(text: " mode.", look: plain),
        ]
        if let note { runs.append(TextRun(text: " \(note)", look: TextLook(color: look.low))) }
        return runs
    }
}

/// The head of a card with figures or a list.
private struct FiguresHead<End: View>: View {
    let icon: Glyph
    var color = rgb(0x06b6d4)
    let title: String
    @ViewBuilder let end: End

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Icon(icon, 14).foregroundStyle(color)
            Line(title, Typography.Size.s13, .semibold)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            end.foregroundStyle(look.theme.color.text.muted).fixedSize()
        }
    }
}

struct ContextCard: View {
    let used: String
    let percent: Double
    let free: String?

    @Environment(\.look) private var look

    /// A whole number shows without its fraction.
    private var figure: String {
        percent == percent.rounded() ? String(Int(percent)) : String(percent)
    }

    var body: some View {
        let fill = percent > 90 ? rgb(0xef4444) : percent > 70 ? rgb(0xeab308) : rgb(0x22c55e)
        NoticeCard(beside: 14, above: 12) {
            FiguresHead(icon: .gauge, title: "Context window") {
                HStack(spacing: 6) {
                    Line(used, Typography.Size.s12, isCode: true)
                    Line("\(figure)%", Typography.Size.s12, isCode: true)
                }
            }
            .padding(.bottom, 9)
            Share(part: percent / 100, fill: fill)
                .background(look.theme.color.surface.accent)
                .clipShape(box(3))
                .frame(height: 5)
                .moves(Motion.Easing.ease.animation(0.3), with: percent)
            if let free {
                Line("\(free) tokens free for the next turn.", Typography.Size.s11)
                    .foregroundStyle(look.theme.color.text.muted)
                    .padding(.top, 8)
            }
        }
    }
}

/// A part of a bar's width.
private struct Share: View {
    let part: Double
    let fill: Color

    var body: some View {
        GeometryReader { bar in
            box(3).fill(fill).frame(width: bar.size.width * min(max(part, 0), 1))
        }
    }
}

struct UsageCard: View {
    let sections: [UsageSection]

    var body: some View {
        let listed = sections.map { section in
            let rows = section.rows.map { ListRow(name: $0.name, badge: nil, about: $0.value, isOff: false) }
            return ListSection(title: section.title, rows: rows, empty: "")
        }
        NoticeCard(beside: 16, above: 14) {
            FiguresHead(icon: .chartColumn, title: "Usage") {
                Line("\(sections.map(\.rows.count).reduce(0, +))", Typography.Size.s11)
            }
            .padding(.bottom, 10)
            ListedSections(sections: listed)
        }
    }
}

/// What an agent has, or the MCP servers.
struct ListCardView: View {
    let list: ListCard

    @Environment(\.look) private var look

    var body: some View {
        let (icon, color): (Glyph, Color) = switch list.of {
        case .skills: (.lightbulb, rgb(0xa78bfa))
        case .hooks: (.webhook, rgb(0xf97316))
        case .commands: (.command, rgb(0x22c55e))
        case .servers: (.plug, rgb(0x06b6d4))
        }
        NoticeCard(beside: 16, above: 14) {
            FiguresHead(icon: icon, color: color, title: list.title) {
                Line("\(list.count)", Typography.Size.s11)
            }
            .padding(.bottom, 10)
            ListedSections(sections: list.sections)
            if let foot = list.foot {
                Rectangle().fill(look.theme.color.border.control).frame(height: 1).padding(.top, 10)
                RichText(content: RichContent(runs: runs(foot), size: Typography.Size.s11), isOnSurface: true)
                    .padding(.top, 8)
            }
        }
    }

    /// Those of the servers are followed by what the colours of their dots mean.
    private func runs(_ foot: String) -> [TextRun] {
        let plain = TextLook(color: look.theme.color.text.muted)
        guard list.of == .servers else { return [TextRun(text: foot, look: plain)] }
        let states: [(UInt32, String)] = [
            (0x22c55e, " connected "), (0xeab308, " needs auth "), (0xef4444, " failed"),
        ]
        var runs = [TextRun(text: "\(foot) ", look: plain)]
        for (color, name) in states {
            runs.append(TextRun(text: "●", look: TextLook(color: rgb(color))))
            runs.append(TextRun(text: name, look: plain))
        }
        return runs
    }
}

private struct ListedSections: View {
    let sections: [ListSection]

    @Environment(\.look) private var look

    var body: some View {
        let muted = look.theme.color.text.muted
        ForEach(Array(sections.enumerated()), id: \.offset) { nth, section in
            VStack(alignment: .leading, spacing: 0) {
                Line(section.title, Typography.Size.s10, .semibold, spacing: 0.04)
                    .foregroundStyle(muted)
                    .padding(.bottom, 4)
                if section.rows.isEmpty {
                    Line(section.empty, Typography.Size.s12).italic().foregroundStyle(muted).padding(.vertical, 4)
                }
                ForEach(Array(section.rows.enumerated()), id: \.offset) { nth, row in
                    ListedRow(row: row)
                    if nth < section.rows.count - 1 {
                        Rectangle().fill(look.theme.color.border.control).frame(height: 1)
                    }
                }
            }
            .padding(.bottom, nth < sections.count - 1 ? 10 : 0)
        }
    }
}

private struct ListedRow: View {
    let row: ListRow

    @Environment(\.look) private var look

    var body: some View {
        let muted = look.theme.color.text.muted
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Line(row.name, Typography.Size.s12, .medium).foregroundStyle(look.high)
                if let badge = row.badge {
                    Line(badge, Typography.Size.s10).foregroundStyle(muted).fixedSize()
                }
            }
            if let about = row.about {
                Line(about, Typography.Size.s11).foregroundStyle(muted)
            }
        }
        .padding(.vertical, 6)
        .opacity(row.isOff ? 0.5 : 1)
    }
}

/// A card whose head stands over a text that scrolls.
private struct TextCard<Head: View, Content: View>: View {
    let height: CGFloat
    @ViewBuilder let head: Head
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        let line = look.theme.color.border.control
        VStack(alignment: .leading, spacing: 0) {
            head.padding(.horizontal, 14).padding(.vertical, 10)
            Rectangle().fill(line).frame(height: 1)
            AtMost(height: height) { content.padding(.vertical, 10) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .clipShape(box(10))
        .onCard(radius: 10, look.theme.color.surface.card, line: line)
    }
}

/// What isn't committed.
struct DiffCard: View {
    /// "3 files changed"
    let files: String
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        TextCard(height: 360) {
            FiguresHead(icon: .filePen, title: "Working-tree diff") {
                Line(files, Typography.Size.s11)
            }
        } content: {
            WideText(
                content: RichContent(
                    text, Typography.Size.s11_5, TextLook(color: look.high, isCode: true),
                    leading: 1.5, wrap: .never
                ),
                beside: 14
            )
        }
    }
}

/// The CLAUDE.md files that the agent reads.
struct MemoryTexts: View {
    let files: [MemoryText]

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 10) {
            ForEach(Array(files.enumerated()), id: \.offset) { _, file in
                TextCard(height: 280) {
                    HStack(spacing: 8) {
                        Icon(.fileText, 14).foregroundStyle(rgb(0xa78bfa))
                        Line(file.path, Typography.Size.s12, isCode: true)
                            .foregroundStyle(look.high)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Line(file.scope, Typography.Size.s10, .semibold, spacing: 0.04)
                            .foregroundStyle(look.theme.color.text.muted)
                            .fixedSize()
                    }
                } content: {
                    RichText(
                        content: RichContent(
                            file.text, Typography.Size.s11_5, TextLook(color: look.high, isCode: true), leading: 1.5
                        ),
                        isOnSurface: true
                    )
                    .padding(.horizontal, 14)
                }
            }
        }
    }
}

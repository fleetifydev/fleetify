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

/// The head of a card with figures.
private struct FiguresHead<End: View>: View {
    let icon: Glyph
    let title: String
    @ViewBuilder let end: End

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Icon(icon, 14).foregroundStyle(rgb(0x06b6d4))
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

    @Environment(\.look) private var look

    var body: some View {
        let muted = look.theme.color.text.muted
        NoticeCard(beside: 16, above: 14) {
            FiguresHead(icon: .chartColumn, title: "Usage") {
                Line("\(sections.map(\.rows.count).reduce(0, +))", Typography.Size.s11)
            }
            .padding(.bottom, 10)
            ForEach(Array(sections.enumerated()), id: \.offset) { nth, section in
                VStack(alignment: .leading, spacing: 0) {
                    Line(section.title, Typography.Size.s10, .semibold, spacing: 0.04)
                        .foregroundStyle(muted)
                        .padding(.bottom, 4)
                    ForEach(Array(section.rows.enumerated()), id: \.offset) { nth, row in
                        VStack(alignment: .leading, spacing: 0) {
                            Line(row.name, Typography.Size.s12, .medium).foregroundStyle(look.high)
                            Line(row.value, Typography.Size.s11).foregroundStyle(muted)
                        }
                        .padding(.vertical, 6)
                        if nth < section.rows.count - 1 {
                            Rectangle().fill(look.theme.color.border.control).frame(height: 1)
                        }
                    }
                }
                .padding(.bottom, nth == 0 ? 10 : 0)
            }
        }
    }
}

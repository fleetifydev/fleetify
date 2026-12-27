import FleetifyCore
import SwiftUI

/// `content`, beside the mark of the agent that it is about
/// (`message/agent-avatar.tsx`).
private struct Told<Content: View>: View {
    let tool: String?
    /// The agent is at it: its mark breathes.
    var works = false
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Group {
                if let tool, !tool.isEmpty { Logo(tool: tool, size: 14) } else { Icon(.bot, 14) }
            }
            .foregroundStyle(look.dim)
            .frame(width: 22, height: 22)
            .onCard(radius: 7, look.srf, line: look.line)
            .background { if works { Halo() } }
            .accessibilityHidden(true)
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 2)
        }
    }
}

/// An edge that grows and fades, again and again.
private struct Halo: View {
    @Environment(\.look) private var look
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if !reduceMotion {
            box(7).phaseAnimator([false, true]) { shape, isOut in
                shape
                    .foregroundStyle(look.ink(isOut ? 0.06 : 0.1))
                    .padding(isOut ? -3 : 0)
            } animation: { _ in
                Motion.Easing.easeInOut.animation(0.8)
            }
        }
    }
}

/// A session works on what it was given (`message/dispatch-cards.tsx`).
struct GivenCard: View {
    let who: OtherAgent
    let task: String?

    @Environment(\.look) private var look
    @Environment(AppModel.self) private var app
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let now = chat.status.given[who.id]
        Told(tool: who.tool, works: true) {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 7) {
                    RichText(content: says)
                        .environment(\.followLink) { [app, id = who.id] _ in app.open(id) }
                    if let stage = now?.stage { badge(stage, now?.about) }
                    HStack(spacing: 2.5) {
                        ForEach(0 ..< 3, id: \.self) { _ in
                            Circle().fill(look.ghost).frame(width: 3, height: 3)
                        }
                    }
                    .accessibilityHidden(true)
                }
                if let doing = now?.doing { Doing(doing: doing) }
            }
        }
    }

    private var says: RichContent {
        var name = TextLook(color: look.med, weight: .medium)
        if who.tool != nil { name.link = .anchor(who.id) }
        var runs = [
            TextRun(text: "Dispatching to ", look: TextLook(color: look.dim)),
            TextRun(text: who.name, look: name),
        ]
        if let task { runs.append(TextRun(text: " — \(task)", look: TextLook(color: look.ghost))) }
        return RichContent(runs: runs, size: Typography.Size.s12)
    }

    private func badge(_ stage: String, _ about: String?) -> some View {
        Line(stage.uppercased(), Typography.Size.s9_5, .semibold, spacing: 0.06)
            .foregroundStyle(look.low)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .onCard(radius: 99, look.srf, line: look.line)
            .fixedSize()
            .help(about ?? "")
    }
}

/// What a session does right now, under a line of its own. It fades out below.
private struct Doing: View {
    let doing: GivenDoing

    @Environment(\.look) private var look

    var body: some View {
        NoHigher(most: 110) { said.frame(maxWidth: .infinity, alignment: .leading) }
            .clipped()
            .mask {
                LinearGradient(
                    stops: [.init(color: .black, location: 0.6), .init(color: .clear, location: 1)],
                    startPoint: .top, endPoint: .bottom
                )
            }
            .padding(.leading, 9.5)
            .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 1.5) }
    }

    @ViewBuilder private var said: some View {
        switch doing {
        case .writes(let text): words(text, TextLook(color: look.dim))
        case .uses(let tool): words("⚙ \(tool)", TextLook(color: look.low, isCode: true))
        case .thinks(let text):
            HStack(alignment: .top, spacing: 0) {
                LitLine.sheen("thinking", Typography.Size.s11_5).fixedSize()
                words(" · \(text)", TextLook(color: look.ghost, isItalic: true))
            }
        }
    }

    private func words(_ text: String, _ style: TextLook) -> some View {
        RichText(content: RichContent(text, Typography.Size.s11_5, style, leading: 1.45))
    }
}

/// What came of the work (`message/dispatch-result-card.tsx`).
struct GivenResultCard: View {
    let who: OtherAgent
    let folder: String?
    let isDone: Bool
    let summary: String

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(AppModel.self) private var app

    var body: some View {
        Told(tool: who.tool) {
            VStack(alignment: .leading, spacing: 8) {
                if who.tool == nil {
                    head(isLit: false).help("Session no longer available")
                } else {
                    let name = "Open \(who.name)'s session"
                    Press(name, radius: 4, hint: name) { app.open(who.id) } content: { head(isLit: $0) }
                }
                if !summary.isEmpty { Whole(flows: [markdown(summary, look, type)]) }
            }
        }
    }

    private func head(isLit: Bool) -> some View {
        let failed = rgb(0xf87171).opacity(0.85)
        return HStack(spacing: 5) {
            Icon(isDone ? .circleCheck : .circleAlert, 11).foregroundStyle(isDone ? look.dim : failed)
            Line(who.name, Typography.Size.s11_5, .medium)
                .foregroundStyle(isLit ? look.high : look.med)
                .overlay(alignment: .bottom) {
                    if isLit { Rectangle().fill(look.high).frame(height: 1) }
                }
                .layoutPriority(1)
            if let folder {
                dot
                HStack(spacing: 2) {
                    Icon(.folderOpen, 9).opacity(0.6)
                    Line(folder, Typography.Size.s11, isCode: true)
                }
                .foregroundStyle(look.dim)
            }
            dot
            Line(isDone ? "done" : "failed", Typography.Size.s11)
                .foregroundStyle(isDone ? look.ghost : failed)
                .fixedSize()
        }
    }

    private var dot: some View { Line("·", Typography.Size.s10).foregroundStyle(look.ghost).fixedSize() }
}

/// Something that a session has to say by itself.
struct ReportCard: View {
    let who: OtherAgent
    let folder: String?
    let level: NoticeTone
    let mark: String
    let message: String

    @Environment(\.look) private var look

    var body: some View {
        let isInfo = level == .info
        let color = rgb(level == .error ? 0xf87171 : level == .warning ? 0xfb923c : 0x60a5fa)
        let dot = color.opacity(isInfo ? 0.85 : 0.9)
        let badge = color.opacity(isInfo ? 0.1 : 0.12)
        let edge = color.opacity(isInfo ? 0.15 : 0.18)
        Told(tool: who.tool) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 7) {
                    Circle().fill(dot).frame(width: 6, height: 6)
                        .background { Circle().fill(badge).padding(-3) }
                    Line(who.name, Typography.Size.s12, .semibold)
                        .foregroundStyle(dot)
                        .padding(.horizontal, 7)
                        .padding(.vertical, 1)
                        .background(box(5).fill(badge))
                        .layoutPriority(1)
                    if let folder {
                        Line("in", Typography.Size.s10).foregroundStyle(look.ghost).opacity(0.6).fixedSize()
                        HStack(spacing: 3) {
                            Icon(.folderOpen, 10).opacity(0.7)
                            Line(folder, Typography.Size.s11, isCode: true)
                        }
                        .foregroundStyle(look.dim)
                    }
                    Spacer(minLength: 0)
                    Line(mark, Typography.Size.s9_5, .semibold, spacing: 0.1)
                        .foregroundStyle(dot)
                        .opacity(0.8)
                        .fixedSize()
                }
                .padding(EdgeInsets(top: 8, leading: 12, bottom: 7, trailing: 12))
                Rectangle().fill(edge).frame(height: 1)
                RichText(
                    content: RichContent(message, Typography.Size.s13, TextLook(color: look.high), leading: 1.6)
                )
                .padding(EdgeInsets(top: 9, leading: 25, bottom: 10, trailing: 12))
            }
            .onCard(radius: 10, color.opacity(isInfo ? 0.05 : 0.06), line: edge)
        }
    }
}

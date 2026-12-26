import FleetifyCore
import SwiftUI

/// How a row unfolds.
private let reveal = Motion.Easing.glide.animation(0.22)
private let revealFade = Motion.Easing.ease.animation(0.2)

/// What an agent did, a line for each tool call (`message/tool-rows.tsx`): one
/// call, which opens onto what came of it.
struct StepRow: View {
    let step: ChatStep

    @Environment(\.look) private var look
    @Environment(\.textPath) private var path
    @Environment(\.stepsMessage) private var message
    @Environment(\.chatReads) private var reads
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let key = "call \(step.id)"
        let state = chat.state(of: key)
        let isOpen = state.isOpen || reads.opensSteps
        Foldable(key: key, isOpen: isOpen) {
            StepBar(
                summary: step.summary,
                hint: step.summary,
                badge: step.failed ? "Failed" : nil,
                isFailed: step.failed,
                isRunning: step.running,
                isOpen: isOpen,
                icon: step.icon,
                action: { if !reads.opensSteps { chat.turn(state, revealing: key) } },
                words: { StepWords(step: step, isLit: $0) }
            )
        } below: {
            StepCard(step: step, message: message ?? path.part)
                .padding(.top, 4)
                .padding(.bottom, 10)
                .padding(.leading, 23)
        }
    }
}

/// Calls made in a row: a line that opens onto theirs.
struct StepGroup: View {
    let icon: String
    let summary: String
    let failed: Int
    let steps: [ChatStep]

    @Environment(\.look) private var look
    @Environment(\.chatReads) private var reads
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let key = "group \(steps.first?.id ?? "")"
        let state = chat.state(of: key)
        let isOpen = state.isOpen || reads.opensSteps
        Foldable(key: key, isOpen: isOpen) {
            StepBar(
                summary: summary,
                hint: nil,
                badge: failed > 0 ? "\(failed) failed" : nil,
                isOpen: isOpen,
                icon: icon,
                action: { if !reads.opensSteps { chat.turn(state, revealing: key) } },
                words: { isLit in
                    Line(summary, Typography.Size.s13, spacing: -0.005).foregroundStyle(isLit ? look.high : look.med)
                }
            )
        } below: {
            Whole(flows: steps.map { step in Flow(top: 1, bottom: 1) { StepRow(step: step) } })
                .padding(.leading, 16)
                .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 1) }
                .padding(.leading, 7)
                .padding(.top, 2)
                .padding(.bottom, 6)
        }
    }
}

/// An agent that the chat's own started.
struct AgentRow: View {
    let title: String
    let status: AgentRun?
    /// The ID of the agent, while its run is known.
    let run: String?

    @Environment(\.look) private var look
    @Environment(AppModel.self) private var app
    @Environment(ChatModel.self) private var chat

    @MainActor private func open() {
        guard let run else { return }
        // Only a chat's own page has a place for it.
        guard app.chat != nil, !app.showsFleet else { return app.notHereYet("The agent's run") }
        app.workspace.openRun(of: run, in: chat.session)
    }

    var body: some View {
        let isRunning = status == .running
        let badge: String? =
            switch status {
            case .failed: "Failed"
            case .stopped: "Stopped"
            default: nil
            }
        StepBar(
            summary: status == nil ? title : "Open this agent's run",
            hint: status == nil ? nil : "Open this agent's run",
            badge: badge,
            isFailed: badge != nil,
            isRunning: isRunning,
            isOpen: false,
            icon: Glyph.bot.rawValue,
            action: run == nil ? nil : open,
            words: { isLit in
                HStack(spacing: 6) {
                    Line(isRunning ? "Running agent" : "Ran agent", Typography.Size.s13, spacing: -0.005)
                        .foregroundStyle(isLit ? look.high : look.med)
                        .fixedSize()
                    Line(title, Typography.Size.s13, .medium, spacing: -0.005).foregroundStyle(look.med)
                }
            }
        )
        .comesIn(Motion.Easing.glide.animation(0.32), from: CGSize(width: 0, height: 4))
    }
}

/// A row, and below it what it opens onto.
private struct Foldable<Bar: View, Below: View>: View {
    let key: String
    let isOpen: Bool
    @ViewBuilder let bar: Bar
    @ViewBuilder let below: () -> Below

    @Environment(ChatModel.self) private var chat

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            bar
            Unfold(isOpen: isOpen, height: reveal, fade: revealFade, content: below)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PageScroll.space)) } action: { frame in
            chat.scroll.placed(key, at: frame)
        }
        .comesIn(Motion.Easing.glide.animation(0.32), from: CGSize(width: 0, height: 4))
    }
}

/// A row's line. Without an `action`, there is nothing to open.
private struct StepBar<Content: View>: View {
    let summary: String
    let hint: String?
    let badge: String?
    var isFailed = false
    var isRunning = false
    let isOpen: Bool
    let icon: String
    let action: (@MainActor () -> Void)?
    /// Its words, told whether the row is lit.
    @ViewBuilder let words: (Bool) -> Content

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        if let action {
            Press(summary, radius: 7, ring: .own, hint: hint, action: action) { line(isHovered: $0) }
                .padding(.horizontal, -8)
        } else {
            line(isHovered: isHovered)
                .onHover { isHovered = $0 }
                .padding(.horizontal, -8)
        }
    }

    private func line(isHovered: Bool) -> some View {
        let isLit = isHovered || isOpen
        let error = look.theme.color.error.text
        return HStack(spacing: 8) {
            Group {
                if isRunning {
                    Spinner(size: 13, stroke: 2, color: look.med)
                } else {
                    Icon(named: icon, 13, stroke: 1.8)
                }
            }
            .frame(width: 15)
            .foregroundStyle(isFailed ? error : isLit || isRunning ? look.med : look.dim)
            words(isLit)
            if let badge {
                Line(badge, Typography.Size.s11, .medium, spacing: -0.005)
                    .foregroundStyle(error)
                    .fixedSize()
                    .padding(.horizontal, 6)
                    .padding(.vertical, 1)
                    .background(box(5).fill(error.opacity(0.12)))
            }
            if action != nil {
                Turning(isOpen: isOpen, 12, reveal)
                    .foregroundStyle(look.dim)
                    .padding(.leading, 2)
                    .opacity(isLit ? 1 : 0)
                    .moves(Motion.Easing.ease.animation(0.14), with: isLit)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 8)
        .frame(height: 28)
        .background {
            box(7)
                .fill(look.ink(isLit && action != nil ? 0.045 : 0))
                .moves(Motion.Easing.ease.animation(0.14), with: isLit)
        }
    }
}

/// What a call did, in words.
private struct StepWords: View {
    let step: ChatStep
    let isLit: Bool

    @Environment(\.look) private var look

    var body: some View {
        let line = step.line
        HStack(spacing: 8) {
            if let server = step.server {
                Icon(.server, 9)
                    .foregroundStyle(look.dim)
                    .frame(width: 16, height: 16)
                    .background(box(4).fill(look.srf))
                    .overlay(box(4).strokeBorder(look.line, lineWidth: 1))
                    .help(server)
            }
            HStack(alignment: .top, spacing: 6) {
                Line(line.verb, Typography.Size.s13, spacing: -0.005)
                    .foregroundStyle(isLit ? look.high : look.med)
                    .fixedSize()
                if let target = line.target {
                    if line.mono {
                        // Smaller letters stand on the line of the others.
                        Line(target, Typography.Size.s12, spacing: -0.01, isCode: true)
                            .foregroundStyle(look.low)
                            .padding(.top, 1)
                    } else {
                        Line(target, Typography.Size.s13, spacing: -0.005).foregroundStyle(look.low)
                    }
                }
                let (added, removed) = (line.added ?? 0, line.removed ?? 0)
                if added > 0 || removed > 0 {
                    HStack(spacing: 5) {
                        if added > 0 {
                            Line("+\(added)", Typography.Size.s11_5, isCode: true).foregroundStyle(rgb(0x4abe7d))
                        }
                        if removed > 0 {
                            Line("−\(removed)", Typography.Size.s11_5, isCode: true).foregroundStyle(rgb(0xf06e6e))
                        }
                    }
                    .fixedSize()
                    .padding(.top, 1)
                }
            }
        }
    }
}

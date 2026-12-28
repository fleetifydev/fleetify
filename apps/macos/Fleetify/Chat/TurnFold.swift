import FleetifyCore
import SwiftUI

/// An agent's turn, its work folded into one line under its answer
/// (`message/turn-fold.tsx`).
struct TurnFold: View {
    let turn: ChatTurn

    @State private var isHovered = false
    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let state = chat.state(of: turn.id)
        VStack(alignment: .leading, spacing: 0) {
            Whole(flows: flows(state), below: turn.answer == nil ? 22 : turn.hasText ? Typography.Message.gap : 6)
                .environment(\.stepsMessage, turn.answer?.messageId)
                .hovers($isHovered)
                .comesIn(Motion.Easing.glide.animation(0.38), from: CGSize(width: 0, height: 8))
            ForEach(turn.after, id: \.id) { message in
                MessageView(message: message)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .environment(\.textPath, TextPath(part: message.id))
            }
        }
    }

    private func flows(_ state: ChatModel.OpenState) -> [Flow] {
        var flows = turn.answer.map { Pieces($0.pieces, look, type).flows } ?? []
        flows.append(
            Flow(top: turn.answer == nil && turn.thoughts.isEmpty ? 0 : 10) {
                VStack(alignment: .leading, spacing: 0) {
                    Stats(
                        id: turn.id, text: turn.text, thoughts: turn.thoughts, thought: turn.thought,
                        isHovered: isHovered && turn.answer != nil
                    ) {
                        TurnChip(turn: turn, isOpen: state.isOpen) { chat.turn(state, revealing: turn.id) }
                    }
                    if state.isOpen { TurnWork(turn: turn) }
                }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PageScroll.space)) } action: { frame in
                    chat.scroll.placed(turn.id, at: frame)
                }
            }
        )
        return flows
    }
}

/// "Worked for 42s · 3 steps", which opens them.
private struct TurnChip: View {
    private static let quick = Motion.Easing.ease.animation(0.18)
    private static let glides = Motion.Easing.glide.animation(0.22)

    let turn: ChatTurn
    let isOpen: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.chatReads) private var reads

    var body: some View {
        let isCard = reads.style == .focused
        let name = [turn.says, turn.spent].compactMap(\.self).joined(separator: " ") + ", " + turn.counted
        Press(name, radius: 16, hint: turn.summary, action: action) { isHovered in
            let isLit = isHovered || isOpen
            HStack(spacing: 8) {
                HStack(spacing: isLit ? -2 : -6) {
                    ForEach(turn.icons, id: \.self) { icon in
                        tile(isLit) { Icon(named: icon, 12) }
                    }
                    if turn.more > 0 {
                        tile(isLit) {
                            Line("+\(turn.more)", Typography.Size.s9_5, .semibold).monospacedDigit()
                                .foregroundStyle(look.low)
                        }
                    }
                }
                .moves(Self.glides, with: isLit)
                HStack(spacing: 3.5) {
                    Line(turn.says, Typography.Size.s12_5, spacing: -0.005).foregroundStyle(isLit ? look.med : look.low)
                    if let spent = turn.spent {
                        Line(spent, Typography.Size.s12_5, .semibold, spacing: -0.005).monospacedDigit()
                            .foregroundStyle(look.high)
                    }
                }
                .fixedSize()
                HStack(spacing: 8) {
                    Circle().frame(width: 3, height: 3).opacity(0.7)
                    Line(turn.counted, Typography.Size.s12_5, spacing: -0.005).monospacedDigit()
                }
                .foregroundStyle(look.dim)
                if turn.failed > 0 { failed }
                Icon(.chevronDown, 13)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .moves(Motion.Easing.glide.animation(0.25), with: isOpen)
                    .foregroundStyle(isHovered ? look.high : look.dim)
            }
            .padding(.leading, 3)
            .padding(.trailing, 10)
            .frame(height: 30)
            .onCard(radius: 16, look.ink(isLit ? 0.05 : isCard ? 0.02 : 0), line: edge(isCard: isCard, isLit: isLit))
            .moves(Self.quick, with: isLit)
        }
        .padding(.leading, isCard ? 0 : -4)
        .accessibilityValue(isOpen ? "Open" : "")
    }

    private func edge(isCard: Bool, isLit: Bool) -> Color {
        guard isCard else { return .clear }
        return isLit ? look.theme.color.border.strong : look.line
    }

    /// A round tile, which lies over the one before it.
    private func tile(_ isLit: Bool, @ViewBuilder content: () -> some View) -> some View {
        let card = look.theme.color.surface.card
        return content()
            .foregroundStyle(isLit ? look.high : look.med)
            .frame(width: 22, height: 22)
            .background(Circle().fill(look.high.opacity(isLit ? 0.17 : 0.13)))
            .background(Circle().fill(card))
            .overlay(Circle().strokeBorder(card, lineWidth: 2))
            .overlay(Circle().strokeBorder(look.high.opacity(isLit ? 0.05 : 0), lineWidth: 2))
    }

    private var failed: some View {
        let error = look.theme.color.error.text
        return Line("\(turn.failed) failed", Typography.Size.s11, .medium)
            .foregroundStyle(error)
            .fixedSize()
            .padding(.vertical, 1)
            .padding(.horizontal, 7)
            .background(Capsule().fill(error.opacity(0.12)))
    }
}

/// What was folded away.
private struct TurnWork: View {
    let turn: ChatTurn

    @Environment(\.look) private var look
    @Environment(\.chatReads) private var reads

    var body: some View {
        let isCard = reads.style == .focused
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(turn.work.enumerated()), id: \.offset) { nth, part in
                Whole(flows: Pieces(part.pieces, look, .slim).flows, below: 2)
                    .environment(\.stepsMessage, part.messageId)
                    .environment(\.textPath, TextPath(part: turn.part(nth)))
            }
        }
        .environment(\.chatType, .slim)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 2)
        .padding(.leading, 17)
        .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 1) }
        .padding(
            isCard
                ? EdgeInsets(top: 10, leading: 12, bottom: 6, trailing: 0)
                : EdgeInsets(top: 8, leading: 1, bottom: 4, trailing: 0)
        )
        .comesIn(Motion.Easing.arrive.animation(0.2), from: CGSize(width: 0, height: -4))
    }
}

extension ChatTurn {
    /// The part of the page that the message `nth` of its work is.
    func part(_ nth: Int) -> String { "\(id) \(nth)" }
}

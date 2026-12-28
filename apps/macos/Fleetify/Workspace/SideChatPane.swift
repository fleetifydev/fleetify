import FleetifyCore
import SwiftUI

/// Questions about a session beside its chat
/// (`workspace/panes/side-chat-view.tsx`).
struct SideChatPane: View {
    let app: AppModel
    let chat: ChatModel
    @Bindable var side: SideChatModel

    @State private var isWriting = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { page in
                ScrollView {
                    Group {
                        if side.turns.isEmpty { intro } else { turns }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .frame(minHeight: page.size.height, alignment: side.turns.isEmpty ? .bottom : .top)
                    .background(SelectionArea(texts: side.texts, scroll: side.scroll))
                    .coordinateSpace(.named(PageScroll.space))
                }
                .scrollIndicators(.never)
            }
            .overlay(alignment: .topTrailing) { PageThumb(place: side.scroll.place) }
            foot.disabled(chat.draft != nil)
        }
        .shows(side)
        .followsLinks(of: app)
        .onAppear { Task { side.startsFocused = false } }
        .onChange(of: side.calls) { side.startsFocused = false }
    }

    private var isWorking: Bool { chat.status.running }
    /// A session that isn't started yet has no agent, though its chat has a
    /// message that greets the user.
    private var canAsk: Bool { chat.draft == nil && !chat.messages.isEmpty }

    // MARK: Nothing was asked yet

    private var intro: some View {
        VStack(alignment: .leading, spacing: 6) {
            Icon(.messagesSquare, 17, stroke: 1.6)
                .foregroundStyle(look.med)
                .frame(width: 32, height: 32)
                .background(box(10).fill(look.ink(0.06)))
                .padding(.bottom, 6)
            Line("Ask on the side", 15, .semibold, spacing: -0.012).foregroundStyle(look.high)
            Paragraph(sideChatIntro(isWorking: isWorking), 13, leading: 1.55)
                .foregroundStyle(look.dim)
                .frame(maxWidth: 380, alignment: .leading)
            VStack(spacing: 6) {
                ForEach(sideChatSuggestions(), id: \.self) { asks in
                    Suggestion(asks: asks) { side.ask(asks) }
                }
            }
            .disabled(!canAsk)
            .opacity(canAsk ? 1 : 0.45)
            .padding(.top, 14)
        }
        .padding(EdgeInsets(top: 24, leading: 20, bottom: 14, trailing: 20))
    }

    // MARK: What was asked

    private var turns: some View {
        VStack(alignment: .leading, spacing: 24) {
            ForEach(side.turns, id: \.id) { SideTurnView(turn: $0) }
        }
        .padding(EdgeInsets(top: 20, leading: 18, bottom: 16, trailing: 18))
    }

    // MARK: The field

    private var foot: some View {
        let title = app.sessions.facts(sessionId: side.session)?.title ?? ""
        let hint = sideChatHint(title: title)
        return VStack(spacing: 0) {
            CodeArea(
                text: $side.written, name: hint, size: 14, line: 21, rows: nil, isCode: false,
                startsFocused: side.startsFocused, calls: side.calls,
                color: look.high, wash: look.ink(0.2), most: 163, focused: { isWriting = $0 },
                entered: { side.send() }
            )
            .background(alignment: .topLeading) {
                if side.text.isEmpty {
                    Line(hint, 14, leading: 1.5).foregroundStyle(look.dim).accessibilityHidden(true)
                }
            }
            .padding(EdgeInsets(top: 13, leading: 16, bottom: 4, trailing: 16))
            HStack(spacing: 8) {
                HStack(spacing: 6) {
                    if isWorking {
                        Pulsing(color: rgb(0x3fb950), size: 6, takes: 1.6)
                            .background(Circle().fill(rgb(0x3fb950, 0.16)).padding(-3))
                    }
                    Line(isWorking ? "Agent working" : "Side chat", 12).foregroundStyle(look.dim).fixedSize()
                    Line("·", 12).foregroundStyle(look.ghost)
                    Line("no tools, not saved to the chat", 12).foregroundStyle(look.ghost)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                AskButton(side: side)
            }
            .padding(EdgeInsets(top: 4, leading: 16, bottom: 8, trailing: 8))
        }
        .background {
            box(18).fill(look.theme.color.surface.sidebar.opacity(0.62))
                .shadows([TokenShadow(look.ink(isWriting ? 0.05 : 0.04), y: 1, inset: true)], radius: 18)
                .contentShape(box(18))
                .onTapGesture { side.focusField() }
        }
        .overlay {
            let border = look.theme.color.border
            box(18).strokeBorder(isWriting ? border.strong : border.subtle, lineWidth: 1).allowsHitTesting(false)
        }
        .overlay {
            box(19).strokeBorder(look.ink(isWriting ? 0.06 : 0), lineWidth: 1).padding(-1).allowsHitTesting(false)
        }
        .moves(Motion.Easing.ease.animation(0.18), with: isWriting)
        .padding(EdgeInsets(top: 6, leading: 14, bottom: 14, trailing: 14))
    }
}

extension View {
    /// Gives what is in here the texts of a side chat, and follows that
    /// meanwhile.
    fileprivate func shows(_ side: SideChatModel) -> some View {
        environment(\.pageTexts, side.texts).task(id: ObjectIdentifier(side)) { await side.follow() }
    }
}

/// Something that people often ask.
private struct Suggestion: View {
    let asks: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Press(asks, radius: 12, action: action) { isHovered in
            let isLit = isHovered && isEnabled
            Paragraph(asks, 13, leading: 1.4)
                .foregroundStyle(isLit ? look.high : look.med)
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .frame(maxWidth: .infinity, minHeight: 38, alignment: .leading)
                .onCard(
                    radius: 12, look.ink(isLit ? 0.045 : 0),
                    line: isLit ? look.theme.color.border.strong : look.line
                )
                .moves(Motion.Easing.ease.animation(0.14), with: isLit)
        }
    }
}

/// A question and what was answered.
private struct SideTurnView: View {
    let turn: SideTurn

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            PartOfWidth(part: 0.85) {
                RichText(content: question, isOnSurface: true)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 9)
                    .background(box(18).fill(look.ink(0.08)).allowsHitTesting(false))
            }
            .environment(\.textPath, TextPath(part: SideChatModel.question(turn)))
            VStack(alignment: .leading, spacing: 0) {
                if !turn.answer.isEmpty {
                    Whole(flows: [markdown(turn.answer, look, .aside, isKept: turn.state != .asking)])
                        .environment(\.textPath, TextPath(part: SideChatModel.answer(turn)))
                } else if turn.state == .asking {
                    HStack(spacing: 8) {
                        Pulsing(color: look.med, size: 7, takes: 1.2)
                        Line("Reading the session…", 13, leading: 1.65).foregroundStyle(look.dim)
                    }
                    .padding(.top, 2)
                }
                // What stands first has no space above it.
                let isFirst = turn.answer.isEmpty
                switch turn.state {
                case .failed(let why):
                    Paragraph(why, 13, leading: 1.5)
                        .foregroundStyle(rgb(look.isDark ? 0xe5735f : 0xc4432b))
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(box(10).fill(rgb(0xe5735f, 0.08)))
                        .padding(.top, isFirst ? 0 : 6)
                case .stopped:
                    Line("Stopped", 12, leading: 1.65).foregroundStyle(look.dim).padding(.top, isFirst ? 0 : 4)
                case .asking, .done: EmptyView()
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var question: RichContent {
        RichContent(
            runs: [TextRun(text: turn.question, look: TextLook(color: look.high))], size: 14, leading: 1.5, spacing: 0
        )
    }
}

/// Asks what is written, or gives up the answer.
private struct AskButton: View {
    let side: SideChatModel

    @Environment(\.look) private var look

    var body: some View {
        let isAsking = side.isAsking
        let isReady = !side.text.allSatisfy(\.isWhitespace)
        let red = rgb(0xf87171)
        Press(isAsking ? "Stop" : "Ask", radius: 8, hint: isAsking ? "Stop" : "Ask") {
            if isAsking { side.stop() } else { side.send() }
        } content: { isHovered in
            Group {
                if isAsking {
                    box(0.75).fill(red).frame(width: 9, height: 9)
                } else {
                    Icon(.arrowUp, 15, stroke: 2.2)
                        .foregroundStyle(isReady ? look.theme.color.button.onPrimary : look.med)
                }
            }
            .frame(width: 28, height: 28)
            .background {
                if isAsking {
                    box(8).fill(red.opacity(isHovered ? 0.18 : 0.12))
                        .overlay(box(8).strokeBorder(red.opacity(0.2), lineWidth: 1))
                } else {
                    box(8).fill(isReady ? look.theme.color.button.primary : look.ink(0.08))
                }
            }
        }
        .disabled(!isAsking && !isReady)
    }
}

/// A dot that comes and goes (`sc-pulse`).
private struct Pulsing: View {
    let color: Color
    let size: CGFloat
    /// There and back, in seconds.
    let takes: Double

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let dot = Circle().fill(color).frame(width: size, height: size)
        if reduceMotion {
            dot
        } else {
            dot.phaseAnimator([false, true]) { dot, isThere in
                dot.opacity(isThere ? 1 : 0.25).scaleEffect(isThere ? 1 : 0.8)
            } animation: { _ in
                Motion.Easing.easeInOut.animation(takes / 2)
            }
        }
    }
}

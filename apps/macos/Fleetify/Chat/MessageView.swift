import FleetifyCore
import SwiftUI

/// A message, whatever it is (`message-content.tsx`, `message/`).
struct MessageView: View, Equatable {
    let message: ChatMessage

    nonisolated static func == (one: Self, other: Self) -> Bool { one.message == other.message }

    var body: some View {
        switch message.body {
        case .note(let icon, let text): NoteLine(icon: icon, text: text)
        case .fromAgent(let title, let folder, let text): FromAgent(title: title, folder: folder, text: text)
        case .mine(let text, let isCommand, let pictures):
            Mine(id: message.id, text: text, isCommand: isCommand, pictures: pictures)
        case .answer(let pieces, let text, let hasText, let thoughts, let thought):
            Answer(id: message.id, pieces: pieces, text: text, hasText: hasText, thoughts: thoughts, thought: thought)
        case .turn(let turn): TurnFold(turn: turn)
        case .summary(let text, let written): Summary(id: message.id, text: text, written: written)
        case .system(let icon, let text): SystemLine(icon: icon, text: text)
        case .failure(let why): Failure(title: "ERROR", why: why).fadesIn()
        case .card(let card): Whole(flows: [cardFlow(card)])
        }
    }
}

// MARK: The user's

/// What the user wrote.
private struct Mine: View {
    private typealias Message = Typography.Message

    let id: String
    let text: [MaybeMention]
    let isCommand: Bool
    let pictures: [Int]

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let shown = pictures.compactMap { place in
            chat.picture("\(id) \(place)") { chat.core.picture(messageId: id, place: place) }
        }
        if !text.isEmpty || !shown.isEmpty {
            PartOfWidth(part: Message.maxWidth) {
                VStack(alignment: .leading, spacing: text.isEmpty ? 0 : 8) {
                    if !shown.isEmpty {
                        Wrapping(gap: 8) {
                            ForEach(Array(shown.enumerated()), id: \.offset) { Picture($1, most: 240, radius: 7) }
                        }
                    }
                    if !text.isEmpty { RichText(content: content, isOnSurface: true) }
                }
                .padding(.horizontal, Message.paddingX)
                .padding(.vertical, Message.paddingY)
                .background(box(Message.radius).fill(look.theme.color.surface.secondary).allowsHitTesting(false))
                .clipShape(box(Message.radius))
            }
            .padding(.bottom, Message.gap)
            .comesIn(Motion.Easing.glide.animation(0.42), from: CGSize(width: 0, height: 16))
        }
    }

    private var content: RichContent {
        let blue = rgb(0x60a5fa)
        let plain = TextLook(
            color: isCommand ? blue : look.high, weight: isCommand ? .medium : .regular, isCode: isCommand
        )
        var mention = plain
        mention.color = blue.opacity(0.9)
        mention.weight = .medium
        mention.frame = TextFrame(fill: blue.opacity(0.12), line: nil, radius: 4, beside: 3)
        return RichContent(
            runs: text.map { TextRun(text: $0.text, look: $0.isMention ? mention : plain) },
            size: type.ownSize,
            leading: Typography.Message.leading,
            spacing: -0.004
        )
    }
}

/// Puts what it holds at the end of the line, over a part of its width at most.
private struct PartOfWidth: Layout {
    let part: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let room = proposal.width.map { $0 * part }
        let size = subviews.first?.sizeThatFits(ProposedViewSize(width: room, height: nil)) ?? .zero
        return CGSize(width: proposal.width ?? size.width, height: size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let room = ProposedViewSize(width: bounds.width * part, height: nil)
        subviews.first?.place(at: CGPoint(x: bounds.maxX, y: bounds.minY), anchor: .topTrailing, proposal: room)
    }
}

/// Lays things beside each other, on as many lines as it takes.
private struct Wrapping: Layout {
    let gap: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let places = places(subviews, within: proposal.width ?? .infinity)
        return CGSize(width: places.map(\.maxX).max() ?? 0, height: places.map(\.maxY).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let places = places(subviews, within: proposal.width ?? bounds.width)
        for (view, place) in zip(subviews, places) {
            let at = CGPoint(x: bounds.minX + place.minX, y: bounds.minY + place.minY)
            view.place(at: at, proposal: ProposedViewSize(place.size))
        }
    }

    private func places(_ subviews: Subviews, within width: CGFloat) -> [CGRect] {
        var places: [CGRect] = []
        var at = CGPoint.zero
        var below: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(ProposedViewSize(width: width, height: nil))
            if at.x > 0, at.x + size.width > width { at = CGPoint(x: 0, y: below + gap) }
            places.append(CGRect(origin: at, size: size))
            at.x += size.width + gap
            below = max(below, at.y + size.height)
        }
        return places
    }
}

/// Input that the app itself gave the agent, in a line.
private struct NoteLine: View {
    let icon: String
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            Icon(named: icon, 11).foregroundStyle(look.ghost)
            RichText(content: RichContent(text, Typography.Size.s11_5, TextLook(color: look.ghost)))
        }
        .padding(.top, -6)
        .padding(.bottom, 14)
        .fadesIn()
    }
}

/// A message from another agent.
private struct FromAgent: View {
    let title: String
    let folder: String?
    let text: String

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 7) {
                Icon(.messagesSquare, 12)
                Line("Message from", Typography.Size.s11_5).fixedSize()
                Line(title, Typography.Size.s11_5, .semibold).foregroundStyle(look.high)
                if let folder {
                    Line(folder, Typography.Size.s11, isCode: true).foregroundStyle(look.ghost)
                }
            }
            .foregroundStyle(look.dim)
            .padding(EdgeInsets(top: 8, leading: 12, bottom: 7, trailing: 12))
            Rectangle().fill(look.line).frame(height: 1)
            Whole(flows: [markdown(text, look, type)])
                .padding(EdgeInsets(top: 9, leading: 12, bottom: 10, trailing: 12))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onCard(radius: 10, look.srf, line: look.line)
        .padding(.top, 4)
        .padding(.bottom, 14)
        .fadesIn()
    }
}

// MARK: An agent's

/// Lays text and rows below each other, with the space that CSS gives them where
/// they meet (`.step-wrap + .md-body`).
@MainActor
struct Pieces {
    private enum Last { case text, rows }

    private(set) var flows: [Flow] = []
    private var last: Last?

    /// `typed` is what shows of the piece that grows.
    init(_ pieces: [ChatPiece], _ look: Look, _ type: ChatType, growing: Int? = nil, typed: String = "") {
        for (nth, piece) in pieces.enumerated() {
            switch piece {
            case .text(let all):
                let text = nth == growing ? typed : all
                if !text.isEmpty { add(text: markdown(text, look, type, isKept: nth != growing)) }
            case .step(let step): add(row: Flow(top: 1, bottom: 1) { StepRow(step: step) })
            case .steps(let icon, let summary, let failed, let steps):
                add(row: Flow(top: 1, bottom: 1) {
                    StepGroup(icon: icon, summary: summary, failed: failed, steps: steps)
                })
            case .agent(let title, let status, let run):
                add(row: Flow(top: 1, bottom: 1) { AgentRow(title: title, status: status, run: run) })
            case .card(let card):
                flows.append(cardFlow(card))
                last = nil
            }
        }
    }

    private mutating func add(text flow: Flow) {
        var flow = flow
        if last == .rows { flow.top = max(flow.top, 12) }
        flows.append(flow)
        last = .text
    }

    private mutating func add(row flow: Flow) {
        var flow = flow
        if last == .text { flow.top = -2 }
        flows.append(flow)
        last = .rows
    }
}

/// What an agent wrote and did.
private struct Answer: View {
    let id: String
    let pieces: [ChatPiece]
    let text: String
    let hasText: Bool
    let thoughts: [String]
    let thought: String

    @State private var isHovered = false
    @Environment(\.look) private var look
    @Environment(\.chatType) private var type

    var body: some View {
        var flows = Pieces(pieces, look, type).flows
        if hasText || !thoughts.isEmpty {
            flows.append(Flow(top: 6) {
                Stats(id: id, text: text, thoughts: thoughts, thought: thought, isHovered: isHovered) {}
            })
        }
        return Whole(flows: flows, below: hasText ? Typography.Message.gap : 6)
            .hovers($isHovered)
            .comesIn(Motion.Easing.glide.animation(0.38), from: CGSize(width: 0, height: 8))
    }
}

/// Below a message: what it `lead`s with, the agent's thoughts, and what to do with
/// the message.
struct Stats<Lead: View>: View {
    let id: String
    let text: String
    let thoughts: [String]
    let thought: String
    let isHovered: Bool
    @ViewBuilder let lead: Lead

    @Environment(\.look) private var look
    @Environment(\.chatReads) private var reads
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let state = chat.state(of: "thoughts \(id)")
        let isOpen = state.isOpen || reads.opensThoughts
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                lead
                HStack(spacing: 9) {
                if !thoughts.isEmpty {
                    ThoughtButton(says: thought, isOpen: isOpen) { chat.turn(state) }
                }
                Spacer(minLength: 0)
                HStack(spacing: 2) {
                    if !text.allSatisfy(\.isWhitespace) { SaveButton(text: text) }
                    CopyButton(text: text, style: .ofMessage(look))
                }
                .opacity(isHovered ? 1 : 0)
                .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
            }
            .frame(minHeight: 22)
            .opacity(isHovered ? 1 : thoughts.isEmpty ? 0 : 0.5)
            .moves(Motion.Easing.ease.animation(0.2), with: isHovered)
            }
            Unfold(isOpen: isOpen, height: Motion.Easing.ease.animation(0.2)) {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(thoughts.enumerated()), id: \.offset) { nth, thought in
                        RichText(
                            content: RichContent(
                                thought, Typography.Size.s12_5, TextLook(color: look.dim, isItalic: true), leading: 1.65
                            )
                        )
                        .place(nth)
                    }
                }
                .padding(.leading, 13)
                .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 2) }
                .padding(.leading, 2)
                .padding(.top, 7)
            }
        }
    }
}

private struct ThoughtButton: View {
    let says: String
    let isOpen: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let name = isOpen ? "Hide reasoning" : "Show reasoning"
        Press(name, radius: 5, hint: name, action: action) { isHovered in
            let isLit = isHovered || isOpen
            HStack(spacing: 6) {
                LogoMark(size: 12).foregroundStyle(isOpen ? look.high : look.med)
                Line(says, Typography.Size.s11, .medium).foregroundStyle(isLit ? look.med : look.dim)
                Turning(isOpen: isOpen, 10, Motion.Easing.ease.animation(0.15)).foregroundStyle(look.ghost)
            }
            .padding(EdgeInsets(top: 2, leading: 2, bottom: 2, trailing: 6))
            .background(box(5).fill(look.ink(isLit ? 0.06 : 0)))
            .moves(Motion.Easing.ease.animation(0.12), with: isLit)
        }
        .fixedSize()
        .padding(.leading, -2)
    }
}

/// The arrow of what opens: it turns down.
struct Turning: View {
    let isOpen: Bool
    let size: CGFloat
    let animation: Animation

    init(isOpen: Bool, _ size: CGFloat, _ animation: Animation) {
        self.isOpen = isOpen
        self.size = size
        self.animation = animation
    }

    var body: some View {
        Icon(.chevronRight, size)
            .rotationEffect(.degrees(isOpen ? 90 : 0))
            .moves(animation, with: isOpen)
    }
}

/// The answer that is being written (`streaming-message.tsx`).
struct LiveAnswerView: View {
    let answer: LiveAnswer

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let pieces = Pieces(answer.pieces, look, type, growing: answer.growing, typed: chat.typed)
        Whole(flows: pieces.flows, below: Typography.Message.gap).fadesIn()
    }
}

// MARK: The app's

/// The summary that a compacted conversation goes on from.
private struct Summary: View {
    let id: String
    let text: String
    let written: Int64?

    @Environment(\.look) private var look
    @Environment(\.chatType) private var type
    @Environment(ChatModel.self) private var chat

    var body: some View {
        let state = chat.state(of: "summary \(id)", isOpen: true)
        VStack(alignment: .leading, spacing: 0) {
            Press("Compaction summary", radius: 5) {
                chat.turn(state)
            } content: { _ in
                HStack(spacing: 7) {
                    LogoMark(size: 14).foregroundStyle(look.high)
                    Line("Compacted successfully", Typography.Size.s12_5, .medium, spacing: -0.01)
                        .foregroundStyle(look.low)
                    Line("· Compaction summary", Typography.Size.s12_5, spacing: -0.01).foregroundStyle(look.dim)
                    Spacer(minLength: 0)
                    HStack(spacing: 8) {
                        if let written {
                            Line(Self.stamp(written), Typography.Size.s11_5).opacity(0.8)
                        }
                        Turning(isOpen: state.isOpen, 12, Motion.Easing.ease.animation(0.15))
                    }
                    .foregroundStyle(look.ghost)
                    .fixedSize()
                }
                .padding(.vertical, 2)
            }
            Unfold(isOpen: state.isOpen, height: Motion.Easing.arrive.animation(0.26)) {
                Whole(flows: [markdown(text, look, type)])
                    .padding(.leading, 21)
                    .padding(.top, 6)
            }
        }
        .padding(.top, 6)
        .padding(.bottom, 14)
        .fadesIn()
    }

    /// `Dec 24, 2026, 10:05 AM`.
    private static func stamp(_ written: Int64) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.dateFormat = "MMM d, yyyy, hh:mm a"
        return format.string(from: Date(timeIntervalSince1970: Double(written) / 1000))
    }
}

/// What the app says in a chat.
private struct SystemLine: View {
    let icon: String
    let text: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 9) {
            Icon(named: icon, 12).foregroundStyle(look.dim).padding(.top, 1)
            RichText(content: RichContent(text, Typography.Size.s12_5, TextLook(color: look.dim)))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .onCard(radius: 8, look.srf, line: look.line)
        .padding(.top, 4)
        .padding(.bottom, 14)
        .fadesIn()
    }
}

/// An error in the chat (`chat-error.tsx`).
struct Failure: View {
    let title: String
    let why: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 9) {
            Icon(.circleAlert, 14).foregroundStyle(look.theme.color.error.text).padding(.top, 1.5)
            VStack(alignment: .leading, spacing: 2) {
                Line(title, Typography.Size.s10, .semibold, spacing: 0.03).foregroundStyle(look.dim)
                RichText(content: RichContent(why, Typography.Size.s13, TextLook(color: look.high)))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .onCard(radius: 11, look.theme.color.surface.sidebar, line: look.line)
        .padding(.top, 8)
        .padding(.bottom, 16)
    }
}

/// A line that says what goes on: that the conversation is compacted, or that a
/// container starts.
struct ProgressLine: View {
    let progress: ChatProgress

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 7) {
            LogoMark(size: 13).foregroundStyle(look.high)
            Line(progress.says, Typography.Size.s12, .medium, spacing: -0.01).foregroundStyle(look.med)
            if let since = progress.since {
                TimelineView(.periodic(from: .now, by: 1)) { time in
                    let seconds = Int(time.date.timeIntervalSince1970) - Int(since / 1000)
                    if seconds >= 5 {
                        Line("\(seconds / 5 * 5)s", Typography.Size.s9_5, isCode: true)
                            .foregroundStyle(look.ghost)
                            .opacity(0.5)
                    }
                }
                .fixedSize()
            }
            if let part = progress.part {
                let share = min(max(part, 0), 1)
                box(2).fill(look.ink(0.1))
                    .overlay(alignment: .leading) { Rectangle().fill(look.high).frame(width: 64 * share) }
                    .clipShape(box(2))
                    .frame(width: 64, height: 3)
                Line("\(Int((share * 100).rounded()))%", Typography.Size.s9_5)
                    .foregroundStyle(look.ghost)
                    .opacity(0.6)
                    .fixedSize()
            }
        }
        .frame(maxWidth: 640, alignment: .leading)
        .padding(.vertical, 8)
    }
}

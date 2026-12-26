import FleetifyCore
import SwiftUI

/// The bodies of the open cards, each under its card's face. They lie over the
/// view that hears the pointer: only what can be pressed keeps it from that.
struct FleetBodies: View {
    let app: AppModel
    let map: FleetMapModel

    @Environment(\.displayScale) private var pixels

    var body: some View {
        ForEach(map.cards, id: \.id) { card in
            if let open = card.open, let work = map.works[card.id] {
                let (spot, id) = (card.spot, card.id)
                FleetCardBody(app: app, map: map, work: work, opened: map.look(of: id))
                    .equatable()
                    .environment(\.cardScale, spot.scale)
                    .frame(width: spot.w)
                    .fixedSize(horizontal: false, vertical: true)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                        if spot.scale > 0 { map.measured(id, height / spot.scale) }
                    }
                    .frame(height: open.body, alignment: .top)
                    .clipped()
                    .opacity(open.opacity * spot.opacity)
                    .stepsBack(unless: spot.isKept)
                    // What is cut off could still be pressed.
                    .allowsHitTesting(open.isWhole)
                    .accessibilityHidden(!open.isOpen)
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel("What \(map.faces[id]?.title ?? "the agent") did")
                    .offset(x: onPixel(spot.x, pixels), y: onPixel(spot.y, pixels) + open.face)
                    .zIndex(card.isSelected ? 1 : 0)
            }
        }
    }
}

/// What an open card tells of its session (`fleet/card-body.tsx`).
private struct FleetCardBody: View, Equatable {
    let app: AppModel
    let map: FleetMapModel
    let work: FleetWork
    let opened: FleetCardLook

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale

    nonisolated static func == (one: Self, other: Self) -> Bool {
        one.work == other.work && one.opened === other.opened
    }

    var body: some View {
        CardColumn(10) {
            if let asks = work.asks { decision(asks) }
            if let broke = work.broke { failure(broke) }
            if let goal = work.goal { asked(goal) }
            stats
            if work.isLoading {
                loading
            } else {
                if !work.plan.isEmpty { plan }
                if !work.helpers.isEmpty { helpers }
                if !work.turns.isEmpty || work.writes != nil {
                    FleetCardTimeline(work: work, map: map, opened: opened)
                }
                if !work.files.isEmpty { FleetCardFiles(work: work, map: map, opened: opened) }
            }
            foot
        }
        .room(.top, 2)
        .room([.horizontal, .bottom], 10)
    }

    // MARK: What it needs, and what broke

    @ViewBuilder
    private func decision(_ asks: FleetAsks) -> some View {
        switch asks {
        case .permission(let request, let tool, let question, let command, let canAlwaysAllow):
            CardColumn(7) {
                CardKicker(title: "Permission", about: tool, color: FleetInk.amber)
                CardText(question, 13, 18.2, .semibold, spacing: -0.005)
                    .foregroundStyle(look.high)
                    .allowsHitTesting(false)
                if !command.isEmpty { CardInset(text: command, map: map) }
                CardRow(6) {
                    Spacer(minLength: 0).allowsHitTesting(false)
                    CardAnswer("Deny") { map.permit(work.id, request, allow: false, always: false) }
                    CardAnswer("Allow") { map.permit(work.id, request, allow: true, always: false) }
                    if canAlwaysAllow {
                        CardAnswer("Always allow", isPrimary: true) {
                            map.permit(work.id, request, allow: true, always: true)
                        }
                    }
                }
            }
        case .questions(let form):
            // Another form is another one's answers.
            FleetCardQuestions(id: work.id, form: form, map: map).id(form.requestId)
        case .reply(let text):
            CardColumn(7) {
                CardKicker(title: "Waiting", about: "your reply", color: FleetInk.amber)
                CardText(text, 12.5, 18.75).foregroundStyle(look.high)
            }
            .allowsHitTesting(false)
        }
    }

    private func failure(_ broke: FleetBroke) -> some View {
        CardColumn(7) {
            CardKicker(title: "Failed", about: broke.verb, color: FleetInk.red)
            if !broke.target.isEmpty {
                CardText(broke.target, 12, 17.4, font: .code)
                    .foregroundStyle(look.high)
                    .lineLimit(2)
                    .allowsHitTesting(false)
            }
            CardInset(text: broke.why, map: map)
        }
    }

    // MARK: What it is about

    private func asked(_ goal: String) -> some View {
        CardColumn(2) {
            CardLine("GOAL", 10.5, 15.75, spacing: 0.04).foregroundStyle(look.ghost)
            CardText(goal, 12.5, 18.125).foregroundStyle(look.high).lineLimit(2)
        }
        .allowsHitTesting(false)
    }

    private var stats: some View {
        CardColumn(4) {
            Wrapped(gap: 12 * scale, below: 4 * scale) {
                fact("\(work.steps)", work.steps == 1 ? "step" : "steps")
                if work.failed > 0 { fact("\(work.failed)", "failed", FleetInk.red) }
                if work.filesChanged > 0 {
                    HStack(spacing: 0) {
                        fact("\(work.filesChanged)", work.filesChanged == 1 ? "file " : "files ")
                        CardChanges(lines: work.lines, size: 11.5, height: 17.25, weight: .semibold, font: .geist)
                    }
                }
                if !work.plan.isEmpty { fact("\(planned)/\(work.plan.count)", "planned") }
                CardLine(work.started, 11.5, 17.25).fixedSize()
            }
            if let doing = work.doing { CardLine(doing, 11.5, 17.25).foregroundStyle(look.med) }
        }
        .foregroundStyle(look.dim)
        .allowsHitTesting(false)
    }

    private var planned: Int { work.plan.count { $0.standing == .done } }

    private func fact(_ count: String, _ what: String, _ color: Color? = nil) -> some View {
        HStack(spacing: 0) {
            CardLine(count, 11.5, 17.25, .semibold).foregroundStyle(color ?? look.high)
            CardLine(" " + what, 11.5, 17.25)
        }
        .fixedSize()
    }

    private var loading: some View {
        CardRow(9) {
            Spinner(size: 14 * scale, stroke: 1.7, color: look.dim)
            CardLine("Loading its work…", 12, 18).foregroundStyle(look.dim)
        }
        .room(.top, 6)
        .room(.bottom, 2)
        .allowsHitTesting(false)
    }

    // MARK: The plan and the sub-agents

    private var plan: some View {
        CardGroup("Plan") {
            CardLine("\(planned) of \(work.plan.count)", 11, 16.5, .medium).foregroundStyle(look.ghost).fixedSize()
        } content: {
            ForEach(Array(work.plan.enumerated()), id: \.offset) { _, todo in
                let (mark, color) = drawn(todo.standing)
                CardRow(8, .top) {
                    CardMark(kind: mark, size: 11, ring: 0.7).room(.top, 3.5)
                    CardText(todo.text, 12, 18)
                        .foregroundStyle(color)
                        .strikethrough(todo.standing == .done)
                }
                .room(.vertical, 3)
                .room(.horizontal, 6)
            }
        }
        .allowsHitTesting(false)
    }

    private func drawn(_ standing: FleetPlanStep) -> (mark: CardMark.Kind, color: Color) {
        switch standing {
        case .done: (.done, look.ghost)
        case .now: (.work, look.high)
        case .open: (.idle, look.med)
        }
    }

    private var helpers: some View {
        CardGroup("Sub-agents", count: work.helperCount) {
            ForEach(Array(work.helpers.enumerated()), id: \.element.id) { nth, helper in
                HelperRow(helper: helper, isFirst: nth == 0)
            }
            let hidden = Int(work.helperCount) - work.helpers.count
            if hidden > 0 { CardMore("+\(hidden) more") }
        }
        .allowsHitTesting(false)
    }

    // MARK: What else can be done

    private var foot: some View {
        // The button that leads in is at the right, beside the replies or, where
        // they leave no room, below them.
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) {
                HStack(spacing: 5 * scale) { replies }
                Spacer(minLength: 6 * scale).allowsHitTesting(false)
                dive
            }
            VStack(alignment: .trailing, spacing: 6 * scale) {
                Wrapped(gap: 5 * scale) { replies }
                dive
            }
        }
    }

    @ViewBuilder private var replies: some View {
        if work.isBusy {
            quick("Stop and redirect") { map.stop(work.id) }
        } else {
            ForEach(work.replies, id: \.name) { reply in
                quick(reply.name) { map.send(reply, to: work.id) }
            }
        }
    }

    private func quick(_ name: String, _ action: @escaping @MainActor () -> Void) -> some View {
        let isSent = opened.sent == name
        return Press(name, radius: 12 * scale) {
            if !isPressedAgain { action() }
        } content: { isHovered in
            CardLine(isSent ? "Sent" : name, 13, 19.5)
                .foregroundStyle(isSent || isHovered ? look.high : look.med)
                .fixedSize()
                .room(.horizontal, 10)
                .modifier(QuickShape(isHovered: isHovered))
        }
    }

    private var dive: some View {
        Press("Dive in", radius: 7 * scale, hint: "Dive in (Enter)") {
            map.dive(into: .agent(sessionId: work.id))
        } content: { isHovered in
            CardRow(7) {
                CardLine("Dive in", 13, 19.5)
                CardLine("↵", 10, 15, .semibold).opacity(0.6)
            }
            .fixedSize()
            .foregroundStyle(look.theme.color.surface.sidebar)
            .room(.leading, 12)
            .room(.trailing, 10)
            .frame(height: 26 * scale)
            .background(box(7 * scale).fill(look.high.opacity(isHovered ? 0.88 : 1)))
        }
    }
}

/// The pill of a quick reply.
private struct QuickShape: ViewModifier {
    let isHovered: Bool

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, line)
            .frame(height: 24 * scale)
            .background {
                box(12 * scale)
                    .fill(look.srf2.opacity(isHovered ? 1 : 0))
                    .overlay(box(12 * scale).strokeBorder(look.theme.color.border.strong, lineWidth: line))
            }
    }
}

/// A sub-agent, and what it does.
private struct HelperRow: View {
    let helper: FleetHelper
    let isFirst: Bool

    @Environment(\.look) private var look
    @Environment(\.cardScale) private var scale
    @Environment(\.cardLine) private var line

    var body: some View {
        CardRow(9, .top) {
            CardMark(kind: helper.isRunning ? .work : helper.hasFailed ? .failed : .done, size: 12, ring: 0.5)
                .frame(width: 14 * scale, height: 18 * scale)
            CardColumn(1) {
                CardLine(helper.name, 12, 18, .medium).foregroundStyle(look.high)
                let does = CardLine(helper.does, 11, 16.5)
                does
                    .foregroundStyle(helper.hasFailed ? look.med : look.dim)
                    .overlay(alignment: .leading) {
                        // `color-mix(in srgb, var(--error) 80%, var(--med))`
                        if helper.hasFailed {
                            does.foregroundStyle(look.theme.color.error.text).opacity(0.8).accessibilityHidden(true)
                        }
                    }
            }
            CardLine(helper.time, 10.5, 15.75).foregroundStyle(look.ghost).fixedSize().room(.top, 2)
        }
        .room(.vertical, 6)
        .padding(.top, isFirst ? 0 : line)
        .overlay(alignment: .top) {
            if !isFirst { Rectangle().fill(look.ink(0.05)).frame(height: line) }
        }
    }
}

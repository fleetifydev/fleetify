import FleetifyCore
import SwiftUI

/// The bar on the composer under Fleet's map (`fleet/fleet-cards.tsx`): who a
/// message goes to, what is known of them, and what can be done from here.
struct FleetBarView: View {
    let app: AppModel
    let map: FleetMapModel
    let bar: FleetBar
    /// How large the window is.
    let window: CGSize

    var body: some View {
        let hasOnlyKeys = bar.head == nil
        VStack(alignment: .leading, spacing: 6) {
            if let head = bar.head { HeadRow(app: app, map: map, head: head, window: window) }
            if !bar.answers.isEmpty { AskRow(ask: bar.ask, answers: bar.answers, press: press) }
            if !bar.acts.isEmpty || !bar.keys.isEmpty { low }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, 9)
        .padding(.horizontal, hasOnlyKeys ? 12 : 10)
        .padding(.bottom, hasOnlyKeys ? 0 : 2)
        .comesIn(Motion.Easing.ease.animation(0.2))
    }

    private func press(_ act: FleetBarAct) {
        app.goOn(from: map.carry(act), on: map)
    }

    /// What can be done, and the keys that do something now.
    private var low: some View {
        Wrapped(gap: 4, below: 2) {
            ForEach(Array(bar.acts.enumerated()), id: \.offset) { _, act in ActButton(act: act, press: press) }
            if !bar.keys.isEmpty {
                KeyLine(keys: bar.keys)
                    .padding(.leading, bar.acts.isEmpty ? 0 : 8)
            }
        }
        .frame(minHeight: 24)
        .padding(.leading, -8)
    }
}

// MARK: Who a message goes to

private struct HeadRow: View {
    let app: AppModel
    let map: FleetMapModel
    let head: FleetBarHead
    let window: CGSize

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            Token(map: map, head: head)
                .modifier(AsWideAs(most: 260))
                .layoutPriority(1)
            if let sub = head.sub { small(sub) }
            switch head.who {
            case .fleet(all: nil):
                FleetLineView(map: map, window: window)
            case .fleet(all: .some(let count)):
                small("Your message goes to every working agent (\(count))")
                Spacer(minLength: 8)
            case .picks:
                Spacer(minLength: 8)
            case .session(let id, _):
                if let facts = head.facts { FactsLine(facts: facts, changes: map.talk.changes) }
                Spacer(minLength: 8)
                MoreButton(app: app, id: id)
            }
        }
        .frame(height: 26)
    }

    private func small(_ text: String) -> some View {
        Line(text, 11.5).foregroundStyle(look.ghost).fixedSize()
    }
}

/// Who it is, and the button that lets go of them.
private struct Token: View {
    let map: FleetMapModel
    let head: FleetBarHead

    @Environment(\.look) private var look

    var body: some View {
        let isSession = if case .session = head.who { true } else { false }
        HStack(spacing: 6) {
            lead
            Line(head.title, 12.5, .semibold)
            let title = isSession ? "Talk to Fleet again (Esc)" : "Clear (Esc)"
            Press(title, radius: 5, hint: title) {
                map.talkToFleetAgain()
            } content: { isHovered in
                Icon(.x, 11, stroke: 2.4)
                    .foregroundStyle(isHovered ? look.high : look.dim)
                    .frame(width: 18, height: 18)
                    .background(box(5).fill(look.high.opacity(isHovered ? 0.1 : 0)))
                    .moves(barFades, with: isHovered)
            }
        }
        .foregroundStyle(look.high)
        .padding(.leading, 7)
        .padding(.trailing, 3)
        .frame(height: 24)
        .background(box(7).fill(look.srf2))
        .help(isSession ? "Messages go to \(head.title)" : "")
    }

    @ViewBuilder private var lead: some View {
        switch head.who {
        case .fleet: LogoMark(size: 14)
        case .picks: EmptyView()
        case .session(_, let standing):
            FleetLead(standing: standing, tool: head.facts?.tool ?? "")
        }
    }
}

/// What stands before a session's name: how it stands, or once it is done its
/// program's logo, which says more than a ring.
struct FleetLead: View {
    let standing: FleetStanding
    let tool: String

    var body: some View {
        Group {
            if standing == .done, !tool.isEmpty {
                Logo(tool: tool, size: 14)
            } else {
                DeskState(standing: standing, across: 13)
            }
        }
        .frame(width: 16, height: 16)
    }
}

/// Opens the menu of the session's card, over this button.
private struct MoreButton: View {
    let app: AppModel
    let id: String

    @State private var place = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        let title = "More (right-click a card)"
        Press(title, radius: 6, hint: title) {
            let menu = Menu.card(id, at: .over(place))
            if app.menu == menu { app.closeMenu() } else { app.open(menu) }
        } content: { isHovered in
            Icon(.ellipsis, 14)
                .foregroundStyle(isHovered ? look.high : look.dim)
                .frame(width: 24, height: 24)
                .background(box(6).fill(look.srf2.opacity(isHovered ? 1 : 0)))
                .moves(barFades, with: isHovered)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
    }
}

// MARK: What is known of a session

/// The branch, what changed, the model, the use and the context. What doesn't
/// fit is cut off.
struct FactsLine: View {
    let facts: FleetBarFacts
    let changes: FolderChanges

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            if let branch = changes.branch ?? facts.branch {
                HStack(spacing: 4) {
                    Icon(.gitBranch, 11)
                    Line(branch, 11, isCode: true)
                }
                .modifier(AsWideAs(least: 96, most: 300))
                .help(branch)
            }
            if changes.plus > 0 || changes.minus > 0 {
                HStack(spacing: 8) {
                    count("+\(changes.plus)", FleetInk.green)
                    count("−\(changes.minus)", FleetInk.red)
                }
            }
            if let files = facts.files { Line(files, 11.5).fixedSize() }
            if let model = facts.model { Line(model, 11.5).fixedSize() }
            if let live = facts.live { LiveFact(live: live) }
            if let used = facts.used { UsedFact(used: used) }
            if let context = facts.context { ContextFact(context: context, gap: 4) }
        }
        .foregroundStyle(look.ghost)
        .frame(minWidth: 0, alignment: .leading)
        .clipped()
    }

    private func count(_ text: String, _ color: Color) -> some View {
        Line(text, 11.5, .semibold).monospacedDigit().foregroundStyle(color).fixedSize()
    }
}

/// What an agent does at the moment, where that is out of the ordinary.
struct LiveFact: View {
    let live: FleetBarLive

    @Environment(\.look) private var look

    var body: some View {
        Line(live.text, 11.5)
            .foregroundStyle(alarm(live.level, look) ?? look.dim)
            .help(live.text)
    }
}

/// How much of a plan it used.
struct UsedFact: View {
    let used: FleetBarUse

    @Environment(\.look) private var look

    var body: some View {
        Line(used.text, 11.5)
            .foregroundStyle(alarm(used.level, look) ?? look.ghost)
            .fixedSize()
            .help(used.hint)
    }
}

/// How full its context is.
struct ContextFact: View {
    let context: FleetBarContext
    let gap: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        let calls = alarm(context.level, look)
        HStack(spacing: gap) {
            Line("ctx", 10.5, isCode: true)
            Capsule()
                .fill(look.srf2)
                .overlay(alignment: .leading) {
                    Rectangle()
                        .fill(calls ?? look.low)
                        .frame(width: 26 * min(max(context.part, 0), 1))
                        .moves(Motion.Easing.ease.animation(0.4), with: context.part)
                }
                .clipShape(Capsule())
                .frame(width: 26, height: 3)
            Line(context.text, 10.5, isCode: true)
        }
        .foregroundStyle(calls ?? look.dim)
        .fixedSize()
        .help(context.hint ?? "")
    }
}

/// The colour of a fact that asks for the user.
@MainActor
private func alarm(_ level: FleetLevel, _ look: Look) -> Color? {
    switch level {
    case .enough: nil
    case .low: FleetInk.amber
    case .out: look.theme.color.error.text
    }
}

// MARK: What can be done

/// How fast the colours of what is pressed here fade.
private let barFades = Motion.Easing.ease.animation(0.12)

/// What the agent asks, and the buttons that answer it.
private struct AskRow: View {
    let ask: String?
    let answers: [FleetBarAct]
    let press: @MainActor (FleetBarAct) -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 4) {
            if let ask {
                Line(ask, 11.5, isCode: true)
                    .foregroundStyle(look.med)
                    .help(ask)
            }
            Spacer(minLength: 8)
            ForEach(Array(answers.enumerated()), id: \.offset) { _, act in
                AnswerButton(act: act, press: press)
            }
        }
        .padding(.vertical, 3)
        .padding(.leading, 10)
        .padding(.trailing, 3)
        .frame(minHeight: 30)
        .background(box(8).fill(FleetInk.amber.opacity(0.07)))
        .overlay { box(8).strokeBorder(FleetInk.amber.opacity(0.22), lineWidth: 1).allowsHitTesting(false) }
    }
}

private struct AnswerButton: View {
    let act: FleetBarAct
    let press: @MainActor (FleetBarAct) -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(act.label, radius: 6, hint: act.hint) {
            press(act)
        } content: { isHovered in
            let color = color(isHovered)
            HStack(spacing: 6) {
                Line(act.label, 11.5)
                if let key = act.key { chip(key) }
            }
            .foregroundStyle(color)
            .padding(.horizontal, 8)
            .frame(height: 24)
            .background(box(6).fill(fill(isHovered)))
            .moves(barFades, with: isHovered)
        }
        .fixedSize()
    }

    private func color(_ isHovered: Bool) -> Color {
        switch act.look {
        case .primary: look.theme.color.surface.sidebar
        case .tint: look.high
        case .danger: isHovered ? FleetInk.red : look.med
        case .plain: isHovered ? look.high : look.med
        }
    }

    private func fill(_ isHovered: Bool) -> Color {
        switch act.look {
        case .primary: look.high.opacity(isHovered ? 0.88 : 1)
        case .tint: look.srf2
        case .danger, .plain: look.srf2.opacity(isHovered ? 1 : 0)
        }
    }

    private func chip(_ key: String) -> some View {
        let under = look.theme.color.surface.sidebar
        return act.look == .primary
            ? DeskKey(key: key, color: under, fill: .clear, edge: under.opacity(0.4))
            : DeskKey(key: key, fill: look.theme.color.surface.card)
    }
}

private struct ActButton: View {
    let act: FleetBarAct
    let press: @MainActor (FleetBarAct) -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(act.label, radius: 6, hint: act.hint) {
            press(act)
        } content: { isHovered in
            let lit = act.look == .danger ? FleetInk.red : look.high
            HStack(spacing: 6) {
                Line(act.label, 13)
                if let key = act.key { Line(key, 13, .semibold).foregroundStyle(look.ghost) }
            }
            .foregroundStyle(isHovered ? lit : look.dim)
            .padding(.horizontal, 8)
            .frame(height: 24)
            .background(box(6).fill(look.srf2.opacity(isHovered ? 1 : 0)))
            .moves(barFades, with: isHovered)
        }
        .fixedSize()
    }
}

/// The keys that do something now, on one quiet line.
private struct KeyLine: View {
    let keys: [FleetKeyRow]

    @Environment(\.look) private var look

    var body: some View {
        Wrapped(gap: 14, isSnug: true, below: 2) {
            ForEach(Array(keys.enumerated()), id: \.offset) { _, row in
                HStack(spacing: 5) {
                    Line(row.keys, 11, .semibold).foregroundStyle(look.dim)
                    Line(row.does, 11)
                }
                .fixedSize()
            }
        }
        .foregroundStyle(look.ghost)
        .padding(.horizontal, 2)
        .accessibilityHidden(true)
    }
}

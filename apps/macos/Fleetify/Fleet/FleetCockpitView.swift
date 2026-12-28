import FleetifyCore
import SwiftUI

/// What the user dived into, in front of the map (`fleet/cockpit.tsx`): the page
/// of an agent, or what was said with Fleet, over the composer that is under the
/// map.
struct FleetInsideView: View {
    let app: AppModel
    let map: FleetMapModel

    @Environment(\.look) private var look

    var body: some View {
        if let inside = map.front.inside {
            let dive = map.dive
            ZStack {
                switch inside {
                case .agent:
                    if let cockpit = map.cockpit {
                        FleetCockpitView(app: app, map: map, cockpit: cockpit).id(ObjectIdentifier(cockpit))
                    }
                case .fleet: FleetWords(app: app, map: map)
                }
            }
            .opacity(dive.content)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(look.theme.color.surface.card)
            // What is under it doesn't hear of the pointer.
            .contentShape(Rectangle())
            .pointer(.arrow)
            .scaleEffect(dive.size)
            .opacity(dive.page)
            .allowsHitTesting(map.front.isDived)
            .accessibilityHidden(!map.front.isDived)
        }
    }
}

/// What was said with Fleet. It ends where the composer starts.
private struct FleetWords: View {
    let app: AppModel
    let map: FleetMapModel

    var body: some View {
        let talk = map.talk
        ZStack {
            if map.front.hasLanded {
                Transcript(chat: talk.chat, isBare: true)
                    .id(ObjectIdentifier(talk.chat))
                    .shows(talk.chat, of: app)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(.bottom, talk.height)
    }
}

private struct FleetCockpitView: View {
    let app: AppModel
    let map: FleetMapModel
    let cockpit: FleetCockpit

    var body: some View {
        VStack(spacing: 0) {
            if let agent = map.front.agent { RunLine(app: app, agent: agent) }
            ZStack {
                if let chat = cockpit.chat { ChatPage(app: app, chat: chat, isInside: true) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

/// The run in one line: how it stands and what it amounts to (`StatusLine`).
private struct RunLine: View {
    let app: AppModel
    let agent: FleetAgent

    @Environment(\.look) private var look

    var body: some View {
        Press(agent.hint, radius: 14, hint: agent.hint) {
            if !app.showsWorkspace { app.workspace.change { $0.toggle() } }
        } content: { isHovered in
            HStack(spacing: 10) {
                DeskState(standing: agent.standing, across: 11)
                Line(agent.word, 12, .semibold)
                    .foregroundStyle(FleetInk.urgent(agent.standing) ?? look.high)
                    .fixedSize()
                if let live = agent.facts.live {
                    dot
                    LiveFact(live: live)
                }
                ForEach(Array(agent.bits.enumerated()), id: \.offset) { _, bit in
                    dot
                    if bit.isFailed {
                        Line(bit.text, 12).foregroundStyle(FleetInk.red).fixedSize()
                    } else {
                        Line(bit.text, 12).fixedSize()
                    }
                }
                if let used = agent.facts.used {
                    dot
                    UsedFact(used: used)
                }
                if let context = agent.facts.context {
                    dot
                    ContextFact(context: context, gap: 5)
                }
            }
            .foregroundStyle(isHovered ? look.med : look.dim)
            .padding(.horizontal, 12)
            .frame(height: 28)
            .background(Capsule().fill(isHovered ? look.srf2 : look.srf))
            .clipShape(Capsule())
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 10)
        .padding(.bottom, 2)
        .padding(.horizontal, 16)
    }

    private var dot: some View {
        Line("·", 12).foregroundStyle(look.ghost).fixedSize()
    }
}

// MARK: The header

/// Whose page it is, after the way back, and what can be done with them.
struct FleetInsideHeader<Panel: View>: View {
    let app: AppModel
    let map: FleetMapModel
    @ViewBuilder let panel: Panel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 12) {
            HStack(spacing: 8) {
                back
                if let agent = map.front.agent {
                    FleetLead(standing: agent.standing, tool: agent.facts.tool)
                    title(agent.title)
                    FactsLine(facts: agent.facts, changes: map.talk.changes)
                        .padding(.leading, 2)
                } else {
                    LogoMark(size: 16).foregroundStyle(look.high)
                    title("Fleet")
                    Line(fleetSays(isRunning: map.talk.composer.state.isRunning), 11.5)
                        .foregroundStyle(look.ghost)
                        .padding(.leading, 2)
                }
            }
            .comesIn(Motion.Easing.ease.animation(0.25))
            .id(map.front.inside)
            .frame(maxWidth: .infinity, alignment: .leading)
            if let cockpit = map.cockpit, let agent = map.front.agent {
                AgentActs(app: app, cockpit: cockpit, agent: agent)
                if app.beside != nil, !app.showsWorkspace { WorkspaceButtons(app: app) }
            } else {
                panel
            }
        }
    }

    /// The way back out, and the slash after it.
    private var back: some View {
        HStack(spacing: 6) {
            let title = "Back to the map (Esc)"
            Press(title, radius: 6, hint: title) {
                map.comeOut()
            } content: { isHovered in
                HStack(spacing: 5) {
                    Icon(.arrowLeft, 14)
                    Line(map.cockpit == nil ? "Map" : "Fleet", 13)
                }
                .foregroundStyle(isHovered ? look.high : look.dim)
                .padding(.leading, 6)
                .padding(.trailing, 8)
                .frame(height: 26)
                .background(box(6).fill(look.srf2.opacity(isHovered ? 1 : 0)))
                .moves(headFades, with: isHovered)
            }
            Line("/", 13).foregroundStyle(look.ghost).padding(.trailing, -2)
        }
        .fixedSize()
        .padding(.leading, -4)
    }

    private func title(_ title: String) -> some View {
        Line(title, 13, .semibold)
            .foregroundStyle(look.high)
            .modifier(AsWideAs(least: 40, most: 240))
            .layoutPriority(1)
            .help(title)
    }
}

/// How fast the colours of the header's buttons fade.
private let headFades = Motion.Easing.ease.animation(0.12)

/// What can be done with an agent (`AgentControls` in `fleet/card-controls.tsx`).
private struct AgentActs: View {
    let app: AppModel
    let cockpit: FleetCockpit
    let agent: FleetAgent

    @State private var more = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 10) {
            if cockpit.isRenaming { AgentNameField(app: app, cockpit: cockpit) }
            HStack(spacing: 2) {
                if agent.isWorking {
                    act("Stop", color: FleetInk.red, lit: FleetInk.red) {
                        box(1.25).frame(width: 8, height: 8)
                    } does: {
                        carry(.stop)
                    }
                }
                act("Restart") { Icon(.rotateBack, 12) } does: { carry(.restart) }
                act("Fork") { Icon(.gitFork, 12) } does: { carry(.fork) }
                act(agent.isPinned ? "Unpin" : "Pin") {
                    Icon(.pin, 12)
                } does: {
                    carry(agent.isPinned ? .unpin : .pin)
                }
                act("More", isOn: isOpen) { Icon(.ellipsis, 13) } does: {
                    if isOpen { app.closeMenu() } else { app.open(.agent(cockpit.id, by: more)) }
                }
                .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { more = $0 }
            }
        }
        .fixedSize()
    }

    private var isOpen: Bool {
        if case .agent = app.menu { true } else { false }
    }

    private func carry(_ deed: FleetDeed) {
        let id = cockpit.id
        cockpit.does { [app] in await app.carry(deed, on: id) }
    }

    private func act(
        _ name: String,
        color: Color? = nil,
        lit: Color? = nil,
        isOn: Bool = false,
        @ViewBuilder icon: @escaping () -> some View,
        does: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 6, hint: name) {
            does()
        } content: { isHovered in
            let isLit = isHovered || isOn
            icon()
                .foregroundStyle(isLit ? lit ?? look.high : color ?? look.dim)
                .frame(width: 26, height: 26)
                .background(box(6).fill(look.srf.opacity(isLit ? 1 : 0)))
                .moves(headFades, with: isLit)
        }
    }
}

/// The agent's name while it is changed.
private struct AgentNameField: View {
    let app: AppModel
    @Bindable var cockpit: FleetCockpit

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            TextField("", text: $cockpit.typedName, prompt: Text(verbatim: "Name"))
                .textFieldStyle(.plain)
                .font(.geist(13))
                .foregroundStyle(look.high)
                .tint(look.high)
                .focused($isFocused)
                .onAppear { isFocused = true }
                .onSubmit { app.keepName(of: cockpit) }
                .accessibilityLabel("Name")
                .padding(.horizontal, 9)
                .frame(width: 205, height: 28)
                .background(box(7).fill(look.theme.color.surface.sidebar))
                .overlay {
                    box(7).strokeBorder(
                        isFocused ? look.high.opacity(0.3) : look.theme.color.border.strong, lineWidth: 1
                    )
                }
            CardAnswer("Save", isPrimary: true) { app.keepName(of: cockpit) }
        }
    }
}

// MARK: Its menu

/// What is rarely done with an agent. The last two ask to be pressed again.
struct FleetAgentMenu: View {
    static let width: CGFloat = 210

    let app: AppModel
    let id: String

    private enum Asks {
        case reset, archive
    }

    @State private var asks: Asks?
    @Environment(\.look) private var look

    var body: some View {
        let resets = asks == .reset
        let archives = asks == .archive
        VStack(alignment: .leading, spacing: 0) {
            row("Rename", .pencil) {
                app.closeMenu()
                if let cockpit { app.startRenaming(cockpit) }
            }
            row(resets ? "Start over? Click again" : "Reset the conversation", .rotateBack) { turn(.reset) }
            if resets {
                row("Yes, reset it", .check, isDanger: true) { app.act(.reset, onCard: id) }
            }
            row(archives ? "Archive it? Click again" : "Archive", .archive) { turn(.archive) }
            if archives {
                row("Yes, archive it", .check, isDanger: true) {
                    app.closeMenu()
                    if let cockpit { app.archiveInside(cockpit) }
                }
            }
        }
        .padding(4)
        .frame(width: Self.width)
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.strong)
        .shadows([TokenShadow(.black.opacity(0.7), y: 14, blur: 36, spread: -14)], radius: 10)
        .fixedSize()
        .comesIn(TokenCurve(x1: 0.2, y1: 0.8, x2: 0.2, y2: 1).animation(0.14))
        // The page may go, or become another agent's.
        .onChange(of: cockpit == nil) { app.closeMenu() }
    }

    private var cockpit: FleetCockpit? {
        app.fleetMap?.cockpit.flatMap { $0.id == id ? $0 : nil }
    }

    private func turn(_ what: Asks) {
        asks = asks == what ? nil : what
    }

    private func row(
        _ name: String, _ icon: Glyph, isDanger: Bool = false, does: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 7) {
            does()
        } content: { isHovered in
            HStack(spacing: 8) {
                Icon(icon, 12)
                Line(name, 13)
                Spacer(minLength: 0)
            }
            .foregroundStyle(isDanger ? FleetInk.red : isHovered ? look.high : look.med)
            .padding(.horizontal, 9)
            .frame(height: 28)
            .background(box(7).fill(look.srf2.opacity(isHovered ? 1 : 0)))
        }
    }
}

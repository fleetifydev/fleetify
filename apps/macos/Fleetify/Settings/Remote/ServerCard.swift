import FleetifyCore
import SwiftUI

/// A saved server (`settings/remote/connection-card.tsx`).
struct ServerCard: View {
    let app: AppModel
    let remote: RemoteModel
    let server: RemoteServer

    /// Where the button of its menu is.
    @State private var button = CGRect.zero
    @Environment(\.look) private var look

    private var card: RemoteModel.Card { remote[server.id] }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Icon(.server, 15)
                .foregroundStyle(look.dim)
                .frame(width: 28, height: 28)
                .onCard(radius: 8, look.srf, line: look.line)
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    Line(server.name, 13.5, .semibold).foregroundStyle(look.high).layoutPriority(1)
                    Line(server.place, 12).foregroundStyle(look.dim).help(server.place)
                }
                .frame(height: 20.25)
                HStack(alignment: .top, spacing: 8) {
                    standing.frame(maxWidth: .infinity, alignment: .leading)
                    HStack(spacing: 4) {
                        step
                        menu
                    }
                }
                if card.asked.contains(.probe) {
                    said("Checking what's on this server…")
                } else if let findings = server.findings {
                    agents(findings.agents)
                    if let blocker = findings.blocker { said(blocker) }
                }
                Paragraph(server.defaults, 12).foregroundStyle(look.dim)
                if let notice = card.notice {
                    Paragraph(notice, 12).foregroundStyle(look.theme.color.error.text)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
    }

    private func said(_ text: String) -> some View { Paragraph(text, 12).foregroundStyle(look.low) }

    // MARK: Its connection

    private var standing: some View {
        VStack(alignment: .leading, spacing: 0) {
            if server.standing.tone == .bad {
                // What went wrong takes the lines it needs, the dot beside the first.
                HStack(alignment: .top, spacing: 7) {
                    Circle().fill(settingsRed).frame(width: 7, height: 7).padding(.top, 5)
                    Paragraph(server.standing.text, 12, .medium, leading: 17 / 12).foregroundStyle(look.med)
                }
                .accessibilityElement(children: .combine)
            } else {
                StandingPill(standing: server.standing)
            }
            if let note = server.note {
                Paragraph(note, 12).foregroundStyle(look.dim).padding(.top, 4)
            }
            if let output = server.output {
                SshOutput(text: output, isOpen: card.showsOutput) { remote[server.id].showsOutput.toggle() }
            }
        }
        // It stands on a line of text, which is 2 pt above it.
        .padding(.top, 6)
    }

    /// The one thing to do about the connection as it stands.
    private var step: some View {
        let name = server.step.name
        let isAsked = if case .run(let deed) = server.step.does { card.asked.contains(deed) } else { false }
        return ServerButton(name, .outline, .init(above: 5, beside: 11), says: name, isFree: !isAsked) {
            switch server.step.does {
            case .run(let deed): remote.run(deed, on: server.id)
            case .ask(let question): remote.servers.open(question: question)
            }
        }
    }

    private var menu: some View {
        let shape = ServerButton.Shape(above: 6, beside: 6)
        return ServerButton("Actions for \(server.name)", .plain, shape, icon: .ellipsis, iconSize: 15, says: nil) {
            remote.turnMenu(of: server.id, by: button, in: app)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
    }

    // MARK: What is on it

    /// `settings/remote/probe-line.tsx`
    @ViewBuilder
    private func agents(_ agents: [ServerAgent]) -> some View {
        if agents.isEmpty { said("No agents found on this server.") } else {
            Wrapped(gap: 6, below: 0) {
                Line("On this server:", 12).foregroundStyle(look.low)
                ForEach(Array(agents.enumerated()), id: \.offset) { nth, agent in
                    if nth > 0 { Line("·", 12).foregroundStyle(look.dim).accessibilityHidden(true) }
                    Line(agent.text, 12).foregroundStyle(agent.signsIn ? rgb(0xca8a04) : look.med)
                }
            }
        }
    }
}

/// What can be done with a server besides connecting to it
/// (`settings/remote/connection-menu.tsx`).
struct ServerMenu: View {
    static let size = CGSize(width: 168, height: 138)

    let app: AppModel
    let id: String

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) {
            ForEach(ServerAction.allCases, id: \.self) { row($0) }
        }
        .padding(4)
        .frame(width: Self.size.width - 2)
        .onCard(radius: 9, look.theme.color.surface.card, line: look.line)
        .shadows(
            [
                TokenShadow(.black.opacity(0.28), y: 10, blur: 30),
                TokenShadow(.black.opacity(0.16), y: 2, blur: 6),
            ],
            radius: 9
        )
    }

    private func row(_ action: ServerAction) -> some View {
        Press(action.rawValue, radius: 8, ring: .accent) {
            app.act(action, onServer: id)
        } content: { isHovered in
            let isOn = isHovered || app.remote?.lit == action
            let (text, fill) = action == .remove ? (settingsRed, settingsRed.opacity(0.1)) : (look.high, look.srf2)
            HStack(spacing: 8) {
                Icon(action.icon, 13)
                Line(action.rawValue, 12, .medium)
            }
            .foregroundStyle(isOn ? text : look.dim)
            .padding(.vertical, 7)
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(box(8).fill(fill).opacity(isOn ? 1 : 0))
            .moves(Motion.Easing.ease.animation(0.12), with: isOn)
        }
    }
}

extension AppModel {
    /// Closes the menu and does what was picked in it.
    func act(_ action: ServerAction, onServer id: String) {
        closeMenu()
        remote?.act(action, on: id, in: self)
    }
}

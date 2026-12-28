import FleetifyCore
import SwiftUI

/// What an agent does that the chat's own started
/// (`workspace/panes/agent-pane.tsx`).
struct AgentPane: View {
    let app: AppModel
    let chat: ChatModel
    let workspace: WorkspaceModel

    @Environment(\.look) private var look

    var body: some View {
        let agent = chat.status.agent
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                if let agent {
                    mark(agent.status).frame(width: 16)
                    Line(agent.description, 13.5, .medium).foregroundStyle(look.high)
                    Line(agent.word, 13).foregroundStyle(hasFailed(agent) ? red : look.med).fixedSize()
                }
                Spacer(minLength: 0)
            }
            .padding(.leading, 14)
            .padding(.trailing, 8)
            .frame(height: 39)
            .padding(.bottom, 1)
            .overlay(alignment: .bottom) { look.line.frame(height: 1) }
            if let agent {
                run(of: agent)
            } else {
                EmptyPane(
                    icon: .activity, title: "No sub-agent activity yet",
                    text: """
                        When the agent hands work off, the sub-agent's live output appears here. Regular tools \
                        (Bash, Read, Edit…) stay inline in the chat.
                        """
                )
            }
        }
    }

    @ViewBuilder
    private func run(of agent: AgentLook) -> some View {
        Group {
            if let run = workspace.run, run.agent == agent.id {
                Transcript(chat: run.chat, isBare: true, isRun: true) {
                    task(agent)
                } under: {
                    outcome(agent)
                }
                .shows(run.chat, of: app)
                .id(ObjectIdentifier(run.chat))
            } else {
                Color.clear
            }
        }
        .onChange(of: agent.id, initial: true) { workspace.show(agent.id, of: chat.session) }
    }

    private var red: Color { look.pick(dark: rgb(0xe5735f), light: rgb(0xc4432b)) }

    private func hasFailed(_ agent: AgentLook) -> Bool { agent.status == .failed || agent.status == .stopped }

    @ViewBuilder
    private func mark(_ status: AgentRun) -> some View {
        switch status {
        case .running: Spinner(size: 12, stroke: 1.7, color: look.med)
        case .done: Icon(.check, 13).foregroundStyle(look.dim)
        case .failed, .stopped: Icon(.x, 13).foregroundStyle(red)
        }
    }

    /// What it was started for.
    private func task(_ agent: AgentLook) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Paragraph(agent.description, 13.5, spacing: -0.005, leading: 1.55).foregroundStyle(look.high)
            if let kind = agent.kind { Paragraph(kind, 12).foregroundStyle(look.dim) }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(box(10).fill(look.theme.color.surface.float))
        .shadows(look.theme.shadow.floatRing, radius: 10)
        .padding(.bottom, 16)
    }

    /// What it came to.
    @ViewBuilder
    private func outcome(_ agent: AgentLook) -> some View {
        if let summary = agent.summary {
            VStack(alignment: .leading, spacing: 4) {
                Line(hasFailed(agent) ? agent.word : "Summary", 12, .medium)
                    .foregroundStyle(hasFailed(agent) ? red : look.dim)
                Paragraph(summary, 13, leading: 1.55).foregroundStyle(look.med)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(box(10).fill(look.ink(0.045)))
            .padding(.top, 16)
        }
    }
}

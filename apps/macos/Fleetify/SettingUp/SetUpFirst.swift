import FleetifyCore
import SwiftUI

/// The agent to use first, and its model (`MainAgentWidget`).
struct SetUpFirst: View {
    let setUp: SetUpModel

    @Environment(\.look) private var look

    var body: some View {
        SetUpPanel {
            VStack(alignment: .leading, spacing: 0) {
                if let first = setUp.first {
                    back(first.agent)
                    ForEach(first.models, id: \.id) { model in
                        row(model.label) {
                            Words(model.label, 12.5, .medium).frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
                            if let window = model.window {
                                Line(window, 10.5).foregroundStyle(look.theme.color.text.pageTertiary).fixedSize()
                            }
                        } action: {
                            setUp.core.pickFirst(of: first.agent.id, model: model.id)
                        }
                    }
                } else {
                    ForEach(setUp.chat.ready, id: \.id) { agent in
                        row(agent.name) {
                            Logo(tool: agent.logo, size: 13)
                            Words(agent.name, 12.5, .medium)
                            Spacer(minLength: 0)
                        } action: {
                            setUp.choose(agent)
                        }
                    }
                }
            }
            .padding(4)
        }
    }

    private func back(_ agent: SetUpAgent) -> some View {
        Press("Back to the agents", radius: 5, ring: .own) {
            setUp.chooseAnother()
        } content: { _ in
            HStack(spacing: 8) {
                Line("←", 11.5)
                Logo(tool: agent.logo, size: 13)
                Line("\(agent.name) · choose a model", 11.5)
                Spacer(minLength: 0)
            }
            .foregroundStyle(look.theme.color.text.pageTertiary)
            .padding(.horizontal, 10)
            .frame(height: 30)
        }
        .padding(.vertical, 1)
    }

    private func row(
        _ name: String, @ViewBuilder content: () -> some View, action: @escaping @MainActor () -> Void
    ) -> some View {
        let content = content()
        return Press(name, radius: 5, ring: .own, action: action) { isHovered in
            HStack(spacing: 10) { content }
                .foregroundStyle(look.high)
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(box(5).fill(look.theme.color.surface.secondary.opacity(isHovered ? 1 : 0)))
                .moves(SetUpLook.quick, with: isHovered)
        }
        .padding(.vertical, 1)
    }
}

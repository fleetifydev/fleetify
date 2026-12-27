import FleetifyCore
import SwiftUI

/// A saved MCP server (`settings/mcp-card.tsx`).
struct ToolCard: View {
    let app: AppModel
    let tools: ToolsModel
    let server: McpServerCard

    /// Where the button of its menu is.
    @State private var button = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 10) {
                    Line(server.name, 13.5, .semibold).foregroundStyle(look.high)
                    pill.layoutPriority(1)
                }
                Line(server.summary, 12, isCode: true).foregroundStyle(look.low)
                if let warning = server.warning { Paragraph(warning, 11.5).foregroundStyle(providerAmber) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if server.needsSignIn { signIn }
            menu
        }
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
        .onCard(radius: 10, look.theme.color.surface.card, line: look.line)
        .padding(.bottom, 10)
    }

    /// How it stands. Unlike the providers' pill, only what goes on moves.
    private var pill: some View {
        HStack(spacing: 7) {
            if server.standing.isBusy {
                WavingDot(color: look.ghost)
            } else {
                Circle().fill(color).frame(width: 7, height: 7)
            }
            Line(server.standing.text, 12, .medium).foregroundStyle(look.med)
        }
        .fixedSize()
        .help(server.error ?? "")
        .accessibilityElement(children: .combine)
    }

    private var color: Color {
        switch server.standing.tone {
        case .good: providerGreen
        case .idle: look.ghost
        case .bad: settingsRed
        case .pending: providerAmber
        }
    }

    private var signIn: some View {
        Press("Authenticate", radius: 7) {
            tools.signIn(to: server.name, in: app)
        } content: { isHovered in
            HStack(spacing: 5) {
                Icon(.logIn, 12)
                Line("Authenticate", 12, .semibold)
            }
            .foregroundStyle(rgb(0x0a0a0a))
            .padding(.vertical, 5)
            .padding(.horizontal, 11)
            .background(box(7).fill(providerAmber))
            .opacity(isHovered ? 0.9 : 1)
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .fixedSize()
    }

    private var menu: some View {
        let isOpen = if case .tool(server.name, _) = app.menu { true } else { false }
        return Press("Actions for \(server.name)", radius: 6) {
            tools.turnMenu(of: server.name, by: button, in: app)
        } content: { _ in
            Icon(.ellipsis, 15)
                .foregroundStyle(look.dim)
                .frame(width: 28, height: 28)
                .background(box(6).fill(look.srf2.opacity(isOpen ? 1 : 0)))
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
    }
}

/// What can be done with a server.
struct ToolMenu: View {
    static let width: CGFloat = 180
    /// One of its rows, and what is around them.
    private static let row: CGFloat = 30
    private static let around: CGFloat = 5

    let app: AppModel
    let tools: ToolsModel
    let name: String

    @Environment(\.look) private var look

    var height: CGFloat { CGFloat(tools.actions(on: name).count) * Self.row + 2 * Self.around }

    var body: some View {
        VStack(spacing: 0) {
            ForEach(tools.actions(on: name), id: \.self) { row($0) }
        }
        .padding(Self.around - 1)
        .frame(width: Self.width - 2)
        .onCard(radius: 8, look.theme.color.surface.card, line: look.line)
        .shadows(
            [
                TokenShadow(.black.opacity(0.5), y: 10, blur: 28),
                TokenShadow(.black.opacity(0.3), y: 2, blur: 6),
            ],
            radius: 8
        )
        .comesIn(Motion.Easing.standard.animation(0.12), from: CGSize(width: 0, height: -4), scale: 0.98)
    }

    private func row(_ action: ToolAction) -> some View {
        Press(action.rawValue, radius: 5) {
            app.act(action, onTool: name)
        } content: { isHovered in
            let isDelete = action == .delete
            HStack(spacing: 8) {
                Icon(action.icon, 12)
                    .foregroundStyle(isDelete ? toolRed : look.dim)
                    .frame(width: 14, alignment: .leading)
                Line(action.rawValue, 12).foregroundStyle(isDelete ? toolRed : look.high)
            }
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: Self.row)
            .background(box(5).fill(look.srf2.opacity(isHovered || tools.lit == action ? 1 : 0)))
        }
    }
}

extension AppModel {
    /// Closes the menu and does what was picked in it.
    func act(_ action: ToolAction, onTool name: String) {
        closeMenu()
        tools?.act(action, on: name, in: self)
    }
}

import FleetifyCore
import SwiftUI

/// The server that a session runs on, in the chat's head
/// (`remote/run-indicator.tsx`).
struct ServerChipView: View {
    let app: AppModel
    let chat: ChatModel

    @State private var place = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        // Read again when one of them changes.
        let _ = (app.servers.now, app.list.entries)
        let id = chat.draft?.state.serverId ?? app.core.serverOf(sessionId: chat.session)
        if let id, let chip = app.core.serverChip(id: id) {
            let isOpen = app.menu.map { isMenu($0, of: id) } ?? false
            Press(chip.name, radius: 5, hint: chip.sentence) {
                app.turnServerMenu(of: id, by: place)
            } content: { isHovered in
                let isLit = isHovered || isOpen
                HStack(spacing: 6) {
                    Circle().fill(toneColor(chip.tone, look)).frame(width: 6, height: 6)
                    Line(chip.name, 12, .medium)
                    Icon(.chevronDown, 11).foregroundStyle(look.ghost)
                }
                .foregroundStyle(isLit ? look.med : look.low)
                .padding(.horizontal, 8)
                .frame(height: 22)
                .background(box(5).fill(look.ink(isLit ? 0.06 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
            }
            .modifier(AsWideAs(most: 220))
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { place = $0 }
        }
    }

    private func isMenu(_ menu: Menu, of id: String) -> Bool {
        if case .serverOf(id, _) = menu { true } else { false }
    }
}

/// What can be done about the server that a session runs on.
struct ServerChipMenu: View {
    static let width: CGFloat = 240

    let app: AppModel
    let id: String

    @Environment(\.look) private var look

    var body: some View {
        let _ = app.servers.now
        if let chip = app.core.serverChip(id: id) {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(chip.rows, id: \.name) { row($0, on: chip) }
                Paragraph(chip.note, 11, leading: 1.45)
                    .foregroundStyle(look.dim)
                    .padding(EdgeInsets(top: 6, leading: 9, bottom: 5, trailing: 9))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(alignment: .top) { look.line.frame(height: 1) }
                    .padding(.top, 3)
            }
            .padding(3)
            .frame(width: Self.width - 2)
            .onCard(radius: 7, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.42), y: 8, blur: 28)], radius: 7)
        }
    }

    private func row(_ row: ServerChipRow, on chip: ServerChip) -> some View {
        Press(row.name, radius: 4) {
            app.act(row.act, on: chip)
        } content: { isHovered in
            Line(row.name, 12.5)
                .foregroundStyle(look.med)
                .padding(.horizontal, 9)
                .padding(.vertical, 5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(box(4).fill(look.ink(isHovered ? 0.06 : 0)))
        }
    }
}

extension AppModel {
    func turnServerMenu(of id: String, by button: CGRect) {
        if case .serverOf(id, _) = menu { return closeMenu() }
        open(.serverOf(id, by: button))
    }

    /// Closes the menu and does what was picked in it.
    func act(_ act: ServerChipAct, on chip: ServerChip) {
        closeMenu()
        switch act {
        case .connect: Task { [core] in _ = await core.runOnServer(deed: .connect, id: chip.id) }
        case .ask(let question): servers.open(question: question)
        case .terminal: openTerminal(on: chip.id, name: chip.name, for: .shell)
        case .settings: openSettings(.remote)
        }
    }
}

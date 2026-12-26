import FleetifyCore
import SwiftUI

/// The servers whose tools the agent gets (`remote/servers-chip.tsx`): a button
/// before "+", for those who have servers.
struct ServersButton: View {
    let composer: ComposerModel
    let servers: ComposerServers

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = composer.open == .servers
        let canOpen = servers.refusal == nil
        Press("Servers", radius: 5, ring: .soft, hint: isOpen ? nil : servers.refusal ?? servers.title) {
            guard canOpen else { return }
            composer.turn(.servers)
        } content: { isHovered in
            let isOn = canOpen && (isOpen || isHovered)
            HStack(spacing: 5) {
                Icon(.server, 11).foregroundStyle(look.dim)
                Line("Servers", 12, .medium, spacing: 0.005)
                if !servers.attached.isEmpty {
                    Line("\(servers.attached.count)", 10.5, .semibold).monospacedDigit().foregroundStyle(look.dim)
                }
            }
            .foregroundStyle(isOn && !isOpen ? look.high : look.low)
            .padding(.vertical, 3)
            .padding(.horizontal, 8)
            .background(box(5).fill(look.ink(isOn ? 0.05 : 0)))
            .moves(Motion.Easing.ease.animation(0.12), with: isOn)
        }
        .opacity(canOpen ? 1 : 0.5)
        .opens(.servers, in: composer)
        .padding(.trailing, 1)
        .fixedSize()
        // The field has what is left of the row.
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { composer.serversWidth = $0 + 2 }
        .onDisappear { composer.serversWidth = 0 }
    }
}

/// The menu of that button, over the composer.
struct ServersMenu: View {
    let app: AppModel
    let composer: ComposerModel
    let servers: ComposerServers

    @State private var isPicking = false
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Servers", 10.5, .medium)
                .foregroundStyle(look.dim)
                .padding(EdgeInsets(top: 5, leading: 9, bottom: 4, trailing: 9))
            if !servers.attached.isEmpty {
                Wrapped(gap: 4) {
                    ForEach(servers.attached, id: \.id) { AttachedServerChip(composer: composer, server: $0) }
                }
                .padding(EdgeInsets(top: 2, leading: 6, bottom: 6, trailing: 6))
            }
            item("Attach server…", isEnabled: !servers.isBusy) {
                isPicking.toggle()
            } content: {
                Icon(.plus, 11).foregroundStyle(look.dim)
                name("Attach server…")
            }
            if isPicking { others }
            if let note = servers.note {
                Paragraph(note.says, 11, leading: 1.45)
                    .foregroundStyle(note.isError ? look.theme.color.error.text : look.dim)
                    .padding(EdgeInsets(top: 6, leading: 9, bottom: 5, trailing: 9))
            }
        }
        .padding(4)
        .frame(width: 278, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
        .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.42), y: -8, blur: 28)], radius: 8)
        .isOpen(in: composer)
        .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
        .padding(.bottom, 6)
    }

    private var others: some View {
        VStack(alignment: .leading, spacing: 1) {
            ForEach(servers.others, id: \.id) { server in
                item(server.name, isEnabled: !servers.isBusy) {
                    isPicking = false
                    composer.act { $0.attachServer(id: server.id) }
                } content: {
                    ServerDot(standing: server.standing)
                    name(server.name).frame(maxWidth: .infinity, alignment: .leading)
                    Line(server.policy, 10.5).foregroundStyle(look.dim).fixedSize()
                }
            }
            item("Manage servers…") {
                composer.close()
                app.openSettings(.remote)
            } content: {
                Icon(.settings, 11).foregroundStyle(look.dim)
                name("Manage servers…")
            }
        }
        .padding(EdgeInsets(top: 2, leading: 12, bottom: 2, trailing: 0))
    }

    private func name(_ text: String) -> some View { Line(text, 12.5, .medium).foregroundStyle(look.high) }

    private func item(
        _ name: String, isEnabled: Bool = true,
        action: @escaping @MainActor () -> Void, @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        Press(name, radius: 5, action: action) { isHovered in
            HStack(spacing: 8) { content() }
                .padding(.vertical, 5)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(box(5).fill(isHovered && isEnabled ? look.srf : .clear))
        }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.6)
    }
}

/// An attached server, with what takes it away again.
private struct AttachedServerChip: View {
    let composer: ComposerModel
    let server: ComposerServer

    @Environment(\.look) private var look

    var body: some View {
        let detach = "Detach \(server.name)"
        HStack(spacing: 5) {
            ServerDot(standing: server.standing)
            Line(server.name, 11.5, .medium).foregroundStyle(look.high)
            Line(server.policy, 10.5).foregroundStyle(look.dim).fixedSize()
            Press(detach, radius: 3, hint: detach) {
                composer.act { $0.detachServer(id: server.id) }
            } content: { isHovered in
                Icon(.x, 10).foregroundStyle(isHovered ? look.high : look.dim).padding(2)
            }
        }
        .padding(EdgeInsets(top: 2, leading: 7, bottom: 2, trailing: 3))
        .onCard(radius: 5, look.srf, line: look.line)
        .help(server.folder ?? "")
    }
}

/// How a connection stands, in a dot.
private struct ServerDot: View {
    let standing: ProviderStanding?

    @Environment(\.look) private var look

    var body: some View {
        Circle().fill(toneColor(standing?.tone ?? .idle, look)).frame(width: 6, height: 6)
    }
}

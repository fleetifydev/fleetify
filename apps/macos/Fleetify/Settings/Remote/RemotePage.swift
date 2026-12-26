import FleetifyCore
import SwiftUI

/// Settings → Remote (`settings/remote-section.tsx`).
struct RemotePage: View {
    let app: AppModel
    let remote: RemoteModel

    @Environment(\.look) private var look

    var body: some View {
        let now = remote.servers.now
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top, spacing: 12) {
                Paragraph("Run agents on your servers, or let agents here work on them.", 13, leading: 1.55)
                    .foregroundStyle(look.low)
                    .padding(.top, 5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                ServerButton("Add server", .primary, icon: .plus, says: "Add server") { remote.add() }
            }
            .padding(.bottom, 16)
            if let error = now.error {
                ErrorBox(why: "Couldn't load your servers: \(error)", beside: 12).padding(.bottom, 12)
            }
            if !now.servers.isEmpty {
                list(now.servers)
            } else if now.isListed {
                empty
            } else if now.error == nil {
                Line("Loading servers…", 13)
                    .foregroundStyle(look.dim)
                    .padding(.vertical, 32)
                    .frame(maxWidth: .infinity)
            }
            if !remote.found.isEmpty { found(remote.found) }
        }
    }

    private func list(_ servers: [RemoteServer]) -> some View {
        SettingCard(below: 0) {
            ForEach(servers, id: \.id) { server in
                if server.id != servers.first?.id { Rectangle().fill(look.line).frame(height: 1) }
                ServerCard(app: app, remote: remote, server: server)
            }
        }
    }

    private var empty: some View {
        VStack(spacing: 0) {
            Paragraph("No servers yet.", 13, .medium, leading: 1.6).foregroundStyle(look.med)
            Paragraph("Add one over SSH to run agents on it, or to let agents here work on it.", 13, leading: 1.6)
                .foregroundStyle(look.dim)
        }
        .multilineTextAlignment(.center)
        .padding(.vertical, 37)
        .padding(.horizontal, 21)
        .frame(maxWidth: .infinity)
        .overlay(
            box(10)
                .strokeBorder(look.theme.color.border.strong, style: StrokeStyle(lineWidth: 1, dash: [3, 3]))
                .allowsHitTesting(false)
        )
    }

    /// The hosts of the ssh config that aren't saved yet.
    private func found(_ hosts: [String]) -> some View {
        Wrapped(gap: 6) {
            Line("Found in ~/.ssh/config:", 12).foregroundStyle(look.dim).padding(.trailing, 2)
            ForEach(hosts, id: \.self) { host in
                let shape = ServerButton.Shape(above: 3, beside: 10, radius: 13, gap: 4)
                let name = "Add \(host)"
                ServerButton(name, .outline, shape, icon: .plus, iconSize: 12, says: host, hint: name) {
                    remote.add(host)
                }
            }
        }
        .padding(.top, 14)
    }
}

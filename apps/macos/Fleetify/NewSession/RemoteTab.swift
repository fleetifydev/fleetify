import FleetifyCore
import SwiftUI

/// The part of the source's menu for servers (`chat/remote-ssh-panel.tsx`,
/// `chat/remote-folder-listing.tsx`): a folder on one is picked, for the agent to
/// run there or to use the server's tools.
struct RemoteTab: View {
    let app: AppModel
    let composer: ComposerModel
    let draft: DraftModel
    let highest: CGFloat

    private static let manage = "Manage servers…"

    @Environment(\.look) private var look

    var body: some View {
        // Asked for again whenever the core tells of something.
        let _ = draft.changes
        switch draft.core.remotePlaces() {
        case .loading: ServerNote(look.dim) { ServerNote.said("Loading servers…") }
        case .failed(let why):
            ServerNote(look.theme.color.error.text) {
                ServerNote.said("Couldn't load your servers: \(why)")
                ServerNoteButton("Retry") { draft.act { $0.lookAt(tab: .remote) } }
            }
        case .servers(let servers):
            if servers.isEmpty { noServers } else { list(servers) }
        case .on(let server, let folder):
            VStack(alignment: .leading, spacing: 0) {
                ServerFolderList(
                    app: app, server: server, folder: folder,
                    highest: SetupText.list(most: 220, in: highest, rest: 190),
                    acts: ServerFolderList.Acts(
                        crumb: { nth in draft.act { $0.openCrumb(nth: nth) } },
                        above: { draft.act { $0.openAbove() } },
                        inside: { name in draft.act { $0.openInside(name: name) } },
                        again: { draft.act { $0.openAgain() } },
                        leave: { draft.act { $0.leaveServer() } }
                    )
                )
                SetupLine()
                foot(folder)
            }
        }
    }

    private func manageServers() {
        composer.close()
        app.openSettings(.remote)
    }

    // MARK: The servers

    private var noServers: some View {
        VStack(spacing: 8) {
            Line("No saved servers yet.", 12, .semibold).foregroundStyle(look.high)
            Paragraph("Add a server over SSH in Settings to browse its folders here.", 11)
                .foregroundStyle(look.dim)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 240)
            Press(Self.manage, radius: 6) {
                manageServers()
            } content: { _ in
                Line(Self.manage, 11, .semibold)
                    .foregroundStyle(look.high)
                    .padding(.vertical, 5)
                    .padding(.horizontal, 11)
                    .onCard(radius: 6, look.srf, line: look.theme.color.border.strong)
            }
            .fixedSize()
            .padding(.top, 2)
        }
        .padding(.vertical, 20)
        .padding(.horizontal, 14)
        .frame(maxWidth: .infinity)
    }

    private func list(_ servers: [RemoteChoice]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(servers, id: \.id) { row($0) }
            }
            .padding(4)
            SetupLine()
            SetupItem(name: Self.manage, radius: 5, fill: look.srf) {
                manageServers()
            } content: {
                HStack(spacing: 9) {
                    Icon(.settings, 11).foregroundStyle(look.dim)
                    Line(Self.manage, 12).foregroundStyle(look.high)
                }
                .padding(.vertical, 6)
                .padding(.horizontal, 9)
            }
            .padding(4)
        }
    }

    private func row(_ server: RemoteChoice) -> some View {
        SetupItem(name: server.name, radius: 5, fill: look.srf) {
            draft.act { $0.openServer(id: server.id) }
        } content: {
            HStack(spacing: 9) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 7) {
                        Line(server.name, 12.5, .medium).foregroundStyle(look.high).layoutPriority(1)
                        Line(server.place, 10.5).foregroundStyle(look.dim)
                    }
                    ServerStanding(standing: server.standing)
                    if let note = server.note { Line(note, 10.5).foregroundStyle(look.dim) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                Icon(.chevronRight, 11).foregroundStyle(look.ghost)
            }
            .padding(.vertical, 6)
            .padding(.horizontal, 9)
        }
    }

    // MARK: What it is picked for

    private func foot(_ folder: RemoteFolder) -> some View {
        let says = folder.mode == .run ? "Run in this folder" : "Attach this folder"
        return VStack(alignment: .trailing, spacing: 8) {
            OneOf(
                name: "This session",
                options: [(ServerMode.run, "Run on server"), (.attach, "Attach to this session")],
                picked: folder.mode,
                isInline: true
            ) { mode in draft.act { $0.pickServerMode(mode: mode) } }
            .frame(maxWidth: .infinity, alignment: .leading)
            Press(says, radius: 4, ring: .soft, hint: folder.refusal) {
                guard folder.canPick, draft.core.pickServerFolder() else { return }
                composer.close()
                draft.act { _ in }
            } content: { _ in
                Line(says, SetupText.size, .semibold)
                    .foregroundStyle(look.theme.color.surface.card)
                    .padding(.vertical, 4)
                    .padding(.horizontal, 12)
                    .background(box(4).fill(look.high))
            }
            .fixedSize()
            .opacity(folder.canPick ? 1 : 0.4)
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
    }
}

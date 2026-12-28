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
        case .loading: note(look.dim) { said("Loading servers…") }
        case .failed(let why):
            note(red) {
                said("Couldn't load your servers: \(why)")
                button("Retry") { draft.act { $0.lookAt(tab: .remote) } }
            }
        case .servers(let servers):
            if servers.isEmpty { noServers } else { list(servers) }
        case .on(let server, let folder):
            VStack(alignment: .leading, spacing: 0) {
                head(server)
                SetupLine()
                if folder.doing == .nothing, let says = server.note { note(look.dim) { said(says) } }
                underWay(folder, on: server)
                if let listing = folder.listing { self.listing(listing) }
                SetupLine()
                foot(folder)
            }
        }
    }

    private var red: Color { look.theme.color.error.text }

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
            item(Self.manage, radius: 5) {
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
        item(server.name, radius: 5) {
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

    // MARK: The folders of one

    private func head(_ server: RemoteChoice) -> some View {
        var standing = server.standing
        if standing.tone == .bad {
            // Its reason is said below.
            standing = ProviderStanding(tone: .bad, text: "Couldn't connect", isBusy: false)
        }
        return HStack(spacing: 8) {
            Press("Back to servers", radius: 4, ring: .soft, hint: "Back to servers") {
                draft.act { $0.leaveServer() }
            } content: { isHovered in
                Icon(.arrowLeft, 12)
                    .foregroundStyle(look.dim)
                    .padding(3)
                    .background(box(4).fill(isHovered ? look.srf : .clear))
            }
            Line(server.name, 12.5, .semibold)
                .foregroundStyle(look.high)
                .frame(maxWidth: .infinity, alignment: .leading)
            StandingPill(standing: standing).fixedSize()
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
    }

    /// What is under way on the server, or failed.
    @ViewBuilder
    private func underWay(_ folder: RemoteFolder, on server: RemoteChoice) -> some View {
        if let question = server.question {
            note(look.dim) {
                Icon(.keyRound, 11)
                said("Waiting for you to sign in…")
                button("Sign in") { app.core.openServerQuestion(id: question) }
            }
        } else {
            switch folder.doing {
            case .nothing: EmptyView()
            case .connecting: busy("Connecting…")
            case .reading: busy("Loading…")
            case .failed(let why):
                note(red) {
                    said(why)
                    button("Retry") { draft.act { $0.openAgain() } }
                    // Without a folder to stay on, the way out is back.
                    if folder.listing == nil {
                        button("Back to servers") { draft.act { $0.leaveServer() } }
                    }
                }
            }
        }
    }

    private func busy(_ says: String) -> some View {
        note(look.dim) {
            Loader(size: 11, stroke: 2, color: look.dim)
            said(says)
        }
    }

    @ViewBuilder
    private func listing(_ listing: RemoteListing) -> some View {
        Wrapped(gap: 2) {
            ForEach(Array(listing.trail.enumerated()), id: \.offset) { nth, crumb in
                if nth > 0 { Icon(.chevronRight, 9).foregroundStyle(look.ghost) }
                Press(crumb.name, radius: 3, ring: .soft, hint: crumb.title) {
                    draft.act { $0.openCrumb(nth: nth) }
                } content: { isHovered in
                    Line(crumb.name, 11, isCode: true)
                        .foregroundStyle(nth == listing.trail.count - 1 ? look.high : look.dim)
                        .padding(.vertical, 1)
                        .padding(.horizontal, 4)
                        .background(box(3).fill(isHovered ? look.srf : .clear))
                }
            }
        }
        .padding(.vertical, 6)
        .padding(.horizontal, 10)
        SetupLine()
        AtMost(height: SetupText.list(most: 220, in: highest, rest: 190)) {
            VStack(alignment: .leading, spacing: 0) {
                if listing.hasAbove {
                    self.folder("..", hint: "Up one folder", color: look.dim) { $0.openAbove() }
                }
                ForEach(listing.entries, id: \.name) { entry in
                    if entry.isFolder {
                        self.folder(entry.name, hint: nil, color: look.high) { $0.openInside(name: entry.name) }
                    } else {
                        parts(entry.name, .fileText, look.dim.opacity(0.5), look.dim)
                    }
                }
                if listing.entries.isEmpty {
                    Line("This folder is empty.", 11)
                        .foregroundStyle(look.dim)
                        .padding(.vertical, 10)
                        .padding(.horizontal, 12)
                }
            }
            .padding(4)
        }
        // Each folder starts at its top.
        .id(listing.path)
    }

    private func folder(
        _ name: String, hint: String?, color: Color, open: @escaping (SessionDraft) -> Void
    ) -> some View {
        item(name, radius: 4, hint: hint) {
            draft.act(open)
        } content: {
            parts(name, .folder, color, look.high)
        }
    }

    private func parts(_ name: String, _ icon: Glyph, _ color: Color, _ text: Color) -> some View {
        HStack(spacing: 8) {
            Icon(icon, 11).foregroundStyle(color)
            Line(name, SetupText.size).foregroundStyle(text)
        }
        .padding(.vertical, 5)
        .padding(.horizontal, 9)
        .frame(maxWidth: .infinity, alignment: .leading)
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

    // MARK: Its parts

    private func item(
        _ name: String, radius: CGFloat, hint: String? = nil,
        action: @escaping @MainActor () -> Void, @ViewBuilder content: () -> some View
    ) -> some View {
        SetupItem(name: name, radius: radius, fill: look.srf, hint: hint, action: action, content: content)
    }

    private func note(_ color: Color, @ViewBuilder _ content: () -> some View) -> some View {
        Wrapped(gap: 8) { content() }
            .foregroundStyle(color)
            .padding(.vertical, 12)
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func said(_ text: String) -> some View { Paragraph(text, SetupText.size) }

    private func button(_ name: String, action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 5, ring: .soft, action: action) { _ in
            Line(name, 11, .semibold)
                .foregroundStyle(look.high)
                .padding(.vertical, 2)
                .padding(.horizontal, 9)
                .onCard(radius: 5, look.srf, line: look.theme.color.border.strong)
        }
        .fixedSize()
    }
}

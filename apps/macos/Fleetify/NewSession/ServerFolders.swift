import FleetifyCore
import SwiftUI

/// The folders of a server, to pick one of them (`chat/remote-ssh-panel.tsx`,
/// `chat/remote-folder-listing.tsx`).
struct ServerFolderList: View {
    /// What a press in it does.
    struct Acts {
        /// Opens a part of the way to the folder that shows.
        let crumb: @MainActor (Int) -> Void
        let above: @MainActor () -> Void
        let inside: @MainActor (String) -> Void
        /// Tries again what failed.
        let again: @MainActor () -> Void
        /// Goes back to the user's other servers.
        var leave: (@MainActor () -> Void)?
    }

    let app: AppModel
    let server: RemoteChoice
    let folder: RemoteFolder
    /// How high the list can be.
    let highest: CGFloat
    let acts: Acts

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            head
            SetupLine()
            if folder.doing == .nothing, let says = server.note { ServerNote(look.dim) { ServerNote.said(says) } }
            underWay
            if let listing = folder.listing { self.listing(listing) }
        }
    }

    private var head: some View {
        var standing = server.standing
        if standing.tone == .bad {
            // Its reason is said below.
            standing = ProviderStanding(tone: .bad, text: "Couldn't connect", isBusy: false)
        }
        return HStack(spacing: 8) {
            if let leave = acts.leave {
                Press("Back to servers", radius: 4, ring: .soft, hint: "Back to servers", action: leave) { isHovered in
                    Icon(.arrowLeft, 12)
                        .foregroundStyle(look.dim)
                        .padding(3)
                        .background(box(4).fill(isHovered ? look.srf : .clear))
                }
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
    private var underWay: some View {
        if let question = server.question {
            ServerNote(look.dim) {
                Icon(.keyRound, 11)
                ServerNote.said("Waiting for you to sign in…")
                ServerNoteButton("Sign in") { app.core.openServerQuestion(id: question) }
            }
        } else {
            switch folder.doing {
            case .nothing: EmptyView()
            case .connecting: busy("Connecting…")
            case .reading: busy("Loading…")
            case .failed(let why):
                ServerNote(look.theme.color.error.text) {
                    ServerNote.said(why)
                    ServerNoteButton("Retry", action: acts.again)
                    // Without a folder to stay on, the way out is back.
                    if folder.listing == nil, let leave = acts.leave {
                        ServerNoteButton("Back to servers", action: leave)
                    }
                }
            }
        }
    }

    private func busy(_ says: String) -> some View {
        ServerNote(look.dim) {
            Loader(size: 11, stroke: 2, color: look.dim)
            ServerNote.said(says)
        }
    }

    @ViewBuilder
    private func listing(_ listing: RemoteListing) -> some View {
        Wrapped(gap: 2) {
            ForEach(Array(listing.trail.enumerated()), id: \.offset) { nth, crumb in
                if nth > 0 { Icon(.chevronRight, 9).foregroundStyle(look.ghost) }
                Press(crumb.name, radius: 3, ring: .soft, hint: crumb.title) {
                    acts.crumb(nth)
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
        AtMost(height: highest) {
            VStack(alignment: .leading, spacing: 0) {
                if listing.hasAbove {
                    row("..", hint: "Up one folder", color: look.dim, open: acts.above)
                }
                ForEach(listing.entries, id: \.name) { entry in
                    if entry.isFolder {
                        row(entry.name, hint: nil, color: look.high) { acts.inside(entry.name) }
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

    private func row(
        _ name: String, hint: String?, color: Color, open: @escaping @MainActor () -> Void
    ) -> some View {
        SetupItem(name: name, radius: 4, fill: look.srf, hint: hint, action: open) {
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
}

/// A line of status, with what can be done about it.
struct ServerNote<Content: View>: View {
    let color: Color
    @ViewBuilder let content: Content

    init(_ color: Color, @ViewBuilder _ content: () -> Content) {
        self.color = color
        self.content = content()
    }

    var body: some View {
        Wrapped(gap: 8) { content }
            .foregroundStyle(color)
            .padding(.vertical, 12)
            .padding(.horizontal, 14)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension ServerNote where Content == Paragraph {
    static func said(_ text: String) -> Paragraph { Paragraph(text, SetupText.size) }
}

struct ServerNoteButton: View {
    let name: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.action = action
    }

    var body: some View {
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

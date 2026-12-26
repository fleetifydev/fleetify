import FleetifyCore
import SwiftUI

/// Says where the session works: in a folder, in a clone of a repository
/// (`chat/git-source-tab.tsx`), or on a server.
struct SourceMenu: View {
    let app: AppModel
    let composer: ComposerModel
    let draft: DraftModel
    /// How high the menu can be.
    let highest: CGFloat

    private static let tabs: [(DraftSource, String)] = [
        (.local, "Local"), (.git, "Git"), (.remote, "Remote"), (.container, "Container"),
    ]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 14) {
                ForEach(Self.tabs, id: \.1) { source, name in tab(source, name) }
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(alignment: .bottom) { SetupLine() }
            switch draft.state.tab {
            case .git: GitTab(app: app, composer: composer, draft: draft, highest: highest)
            case .remote: RemoteTab(app: app, composer: composer, draft: draft, highest: highest)
            case .local, .container: local
            }
        }
    }

    private func tab(_ source: DraftSource, _ name: String) -> some View {
        let isOn = draft.state.tab == source
        return Press(name, radius: 4) {
            switch source {
            case .local, .git, .remote: draft.act { $0.lookAt(tab: source) }
            case .container: notHereYet("Starting in a container")
            }
        } content: { isHovered in
            let isLit = isOn || isHovered
            Line(name, SetupText.size, isOn ? .semibold : .medium)
                .foregroundStyle(isLit ? look.high : look.dim)
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
                .padding(.top, 10)
                .padding(.bottom, 9)
                .overlay(alignment: .bottom) {
                    if isOn { box(1).fill(look.high).frame(height: 1.5).offset(y: 1) }
                }
        }
        .fixedSize()
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private func notHereYet(_ what: String) {
        composer.close()
        app.notHereYet(what)
    }

    private var local: some View {
        SetupItem(name: "Browse local folder", radius: 5, fill: look.srf) {
            draft.askForFolder()
        } content: {
            HStack(spacing: 10) {
                Icon(.folderOpen, 13).foregroundStyle(look.dim)
                VStack(alignment: .leading, spacing: 1) {
                    Line("Browse local folder", 12.5, .medium).foregroundStyle(look.high)
                    Line("Pick a folder already on your machine", 11).foregroundStyle(look.dim)
                }
            }
            .padding(.vertical, 8)
            .padding(.horizontal, 10)
        }
        .padding(4)
    }
}

/// The part of the menu for repositories.
private struct GitTab: View {
    let app: AppModel
    let composer: ComposerModel
    @Bindable var draft: DraftModel
    let highest: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        // Asked for again whenever the core tells of something.
        let _ = draft.changes
        let list = draft.core.repositories(typed: draft.filter)
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 6) {
                SetupHeading(text: "Clone from URL", size: 9.5, weight: .semibold, spacing: 0.6)
                address
                if let why = draft.refused { Refusal(why: why, size: 10.5) }
            }
            .padding(.vertical, 9)
            .padding(.horizontal, 10)
            SetupLine()
            if case .notConnected = list {
                notConnected
            } else {
                HStack(spacing: 7) {
                    Icon(.search, 11).foregroundStyle(look.dim)
                    BareField(hint: "Filter repositories…", size: SetupText.size, text: $draft.filter)
                }
                .padding(.vertical, 7)
                .padding(.horizontal, 10)
                SetupLine()
                AtMost(height: SetupText.list(most: 240, in: highest, rest: 142)) {
                    VStack(alignment: .leading, spacing: 0) { rows(of: list) }.padding(4)
                }
            }
        }
    }

    private var address: some View {
        let isChecking = draft.state.isChecking
        let canUse = draft.hasAddress
        let says = isChecking ? "Checking…" : "Use"
        return HStack(spacing: 0) {
            Icon(.github, 11).foregroundStyle(look.dim).padding(.leading, 9).padding(.trailing, 7)
            BareField(
                hint: "owner/repo or https://github.com/owner/repo", size: 11, isCode: true, text: $draft.address
            )
            .onSubmit { draft.useAddress() }
            .disabled(isChecking)
            .opacity(isChecking ? 0.6 : 1)
            .padding(.vertical, 6)
            Press(says, radius: 5) {
                draft.useAddress()
            } content: { _ in
                Words(says, 11, .semibold)
                    .foregroundStyle(canUse ? look.theme.color.surface.card : look.dim)
                    .padding(.horizontal, 12)
                    .frame(maxHeight: .infinity)
                    .background(look.high.opacity(canUse ? 1 : 0))
                    .moves(Motion.Easing.ease.animation(0.12), with: canUse)
                    .overlay(alignment: .leading) { Rectangle().fill(look.line).frame(width: 1) }
            }
            .fixedSize(horizontal: true, vertical: false)
            .disabled(!canUse)
        }
        .fixedSize(horizontal: false, vertical: true)
        .onCard(radius: 6, look.srf2, line: look.line)
    }

    private var notConnected: some View {
        VStack(spacing: 8) {
            Line("GitHub not connected", 12, .semibold).foregroundStyle(look.high)
            Paragraph(
                "Connect GitHub to browse your repositories. You can still use any public repo by URL above.", 11
            )
            .foregroundStyle(look.dim)
            .multilineTextAlignment(.center)
            .frame(maxWidth: 240)
            Press("Connect GitHub", radius: 6) {
                app.connectGitHub()
            } content: { _ in
                Line("Connect GitHub", 11, .semibold)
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

    @ViewBuilder
    private func rows(of list: RepositoryList) -> some View {
        switch list {
        case .loading, .notConnected: says("Loading repositories…")
        case .failed(let why): Refusal(why: why, size: 11).padding(10)
        case .listed(let repositories):
            if repositories.isEmpty { says("No repositories found.") }
            ForEach(repositories, id: \.url) { row($0) }
        }
    }

    private func says(_ text: String) -> some View {
        Line(text, SetupText.size)
            .foregroundStyle(look.dim)
            .padding(.vertical, 18)
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity)
    }

    private func row(_ repository: Repository) -> some View {
        SetupItem(
            name: repository.name, radius: 4, fill: look.srf, hint: repository.about ?? repository.name
        ) {
            draft.clone(repository)
        } content: {
            HStack(spacing: 8) {
                Circle()
                    .fill(repository.isPrivate ? look.dim : rgb(0x78b48c, 0xf2 / 255))
                    .frame(width: 6, height: 6)
                    .frame(width: 10)
                HStack(alignment: .firstTextBaseline, spacing: 7) {
                    Words(repository.name, 11.75, .medium)
                        .foregroundStyle(look.high)
                        // At most 60 % of what is left of the row for it.
                        .modifier(AsWideAs(most: 177))
                        .layoutPriority(1)
                    if let about = repository.about { Words(about, 10.75).foregroundStyle(look.dim) }
                }
                .frame(height: 11.75 * Typography.Body.leading)
            }
            .padding(.vertical, 5)
            .padding(.horizontal, 8)
        }
    }
}

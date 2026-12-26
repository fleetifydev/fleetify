import AppKit
import FleetifyCore
import SwiftUI

/// The dialog over the whole window in which the user signs in to GitHub.
struct GitHubDialog: View {
    let gitHub: GitHubModel
    /// How high the window is.
    let window: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                .onTapGesture { gitHub.close() }
                .accessibilityHidden(true)
            AtMost(height: window * 0.85 - 2) {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: 0) {
                        Line("GitHub", 14, .semibold)
                            .foregroundStyle(look.high)
                            .accessibilityAddTraits(.isHeader)
                        Spacer(minLength: 0)
                        Press("Close", radius: 6, ring: .own) {
                            gitHub.close()
                        } content: { _ in
                            Icon(.x, 14).foregroundStyle(look.low).frame(width: 26, height: 26)
                        }
                    }
                    .padding(.bottom, 12)
                    Paragraph(
                        """
                        Fleetify and your agents use this GitHub sign-in: pull requests, private repositories, and \
                        the GitHub plugin's tools.
                        """, 11.5
                    )
                    .foregroundStyle(look.low)
                    .padding(.bottom, 4)
                    GitHubTile(gitHub: gitHub)
                    PluginButton(name: "Done", skin: .solid(7, look), above: 6, beside: 16) {
                        gitHub.close()
                    } content: {
                        Line("Done", 12.5, .semibold)
                    }
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.top, 14)
                }
                .padding(20)
            }
            .frame(maxWidth: 518)
            .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.4), y: 20, blur: 60)], radius: 12)
            // A press on the dialog isn't one on what is around it.
            .contentShape(box(12))
            .onTapGesture {}
            .padding(20)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .accessibilityLabel("Connect GitHub")
        .task { await gitHub.follow() }
    }
}

/// Who is signed in to GitHub, and how one signs in
/// (`integrations/github-integration-tile.tsx`).
private struct GitHubTile: View {
    let gitHub: GitHubModel

    @Environment(\.look) private var look

    var body: some View {
        let shown = gitHub.look
        VStack(alignment: .leading, spacing: 0) {
            if shown.isKnown {
                header(shown)
                if shown.isOn, shown.identity == nil { ways(shown).padding(.top, 14) }
                if let attempt = shown.attempt { waits(attempt) }
                if shown.isOn, case .oauth(_, _, let organizations)? = shown.identity {
                    Organizations(gitHub: gitHub, all: organizations, canAdd: shown.attempt == nil).padding(.top, 14)
                }
                if shown.isOn, shown.identity != nil {
                    PluginButton(
                        name: "Disconnect", skin: .outline(look.high, look.line, radius: 6), above: 6, beside: 12
                    ) {
                        gitHub.core.disconnect()
                    } content: {
                        Line("Disconnect", 12)
                    }
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.top, 12)
                }
                if let error = shown.error {
                    Paragraph(error, 11.5).foregroundStyle(settingsRed).padding(.top, 10)
                }
            } else {
                Loader(size: 18, stroke: 2, color: look.dim)
                Line("Loading…", 13).foregroundStyle(look.low)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 14)
        .padding(.horizontal, 16)
        .onCard(radius: 10, look.theme.color.surface.card, line: look.line)
    }

    /// Who is signed in, and how.
    private func header(_ shown: GitHubLook) -> some View {
        let (name, how): (String, String) =
            switch shown.identity {
            case .oauth(let login, let since, _): ("@\(login)", "via Fleetify OAuth · \(Self.day(since))")
            case .cli(let login): ("@\(login)", "via gh CLI")
            case nil: ("GitHub", "Not connected. Used for PR creation and repo context.")
            }
        return HStack(spacing: 12) {
            Icon(.github, 22).foregroundStyle(look.ink(1))
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 8) {
                    Line(name, 13.5, .medium).foregroundStyle(look.high)
                    if shown.identity != nil {
                        StandingPill(
                            standing: ProviderStanding(
                                tone: shown.isOn ? .good : .idle, text: shown.isOn ? "Connected" : "Paused",
                                isBusy: false
                            )
                        )
                    }
                }
                Line(how, 12).foregroundStyle(look.low)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            SettingSwitch(name: "GitHub", isOn: shown.isOn, isBright: true) { gitHub.core.turn(on: !shown.isOn) }
        }
    }

    /// The day that the account was linked, here.
    private static func day(_ since: Int64?) -> String {
        guard let since else { return "Invalid Date" }
        let writes = DateFormatter()
        writes.locale = Locale(identifier: "en_US_POSIX")
        writes.dateFormat = "M/d/yyyy"
        return writes.string(from: Date(timeIntervalSince1970: Double(since) / 1000))
    }

    /// The two ways to sign in.
    private func ways(_ shown: GitHubLook) -> some View {
        let by = shown.attempt?.by
        let cli = if case .signedIn(let login) = shown.cli { "Use GitHub CLI · @\(login)" } else { "Use GitHub CLI" }
        return VStack(spacing: 7) {
            WayRow(name: "Connect with GitHub", icon: .github, isWhite: true, isUnderway: by == .oauth) {
                gitHub.core.connect(by: .oauth)
            }
            .disabled(by == .cli)
            WayRow(
                name: cli, icon: .terminal, isWhite: false, badge: shown.cli == .missing ? "Not Installed" : nil,
                isUnderway: by == .cli
            ) {
                gitHub.core.connect(by: .cli)
            }
            .disabled(shown.cli == .missing || shown.cli == .unknown || by == .oauth)
        }
    }

    /// What the user does meanwhile, in the browser.
    @ViewBuilder
    private func waits(_ attempt: GitHubAttempt) -> some View {
        if attempt.by == .oauth || attempt.code != nil || attempt.page != nil {
            Group {
                if attempt.by == .oauth { waitsForPage(attempt.page) } else { waitsForCode(attempt.code, attempt.page) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 11)
            .padding(.horizontal, 12)
            .onCard(radius: 8, look.srf, line: look.line)
            .padding(.top, 12)
        }
    }

    /// `page` is the one that the browser couldn't be opened for.
    private func waitsForPage(_ page: String?) -> some View {
        HStack(spacing: 10) {
            HStack(spacing: 8) {
                Loader(size: 13, stroke: 2, color: look.dim)
                VStack(alignment: .leading, spacing: 2) {
                    Line("Waiting for GitHub authorization…", 12.5, leading: 1.3).foregroundStyle(look.high)
                    Paragraph(
                        page == nil
                            ? "Complete the flow in your browser, or cancel to try again."
                            : "Your browser couldn't be opened. Copy the link and open it yourself.", 11
                    )
                    .foregroundStyle(look.dim)
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            if let page {
                SmallButton("Copy link") {
                    copyToPasteboard(page)
                } content: {
                    Icon(.copy, 11)
                    Line("Copy link", 11, .medium)
                }
            }
            SmallButton("Cancel") { gitHub.core.cancel() } content: { Line("Cancel", 11, .medium) }
        }
    }

    private func waitsForCode(_ code: String?, _ page: String?) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Over("One-time code").padding(.bottom, 6)
            if let code {
                Wrapped(gap: 10) {
                    Line(code, 17, .bold, spacing: 0.18, isCode: true)
                        .foregroundStyle(look.high)
                        .padding(.vertical, 4)
                        .padding(.horizontal, 10)
                        .background(box(6).fill(look.srf2))
                    SmallButton("Copy") {
                        copyToPasteboard(code)
                    } content: {
                        Icon(.copy, 11)
                        Line("Copy", 11, .medium)
                    }
                    if let page {
                        SmallButton("Open browser") {
                            openPage(page)
                        } content: {
                            Line("Open browser", 11, .medium)
                            Icon(.externalLink, 10)
                        }
                    }
                }
            }
            SmallButton("Stop waiting") { gitHub.core.cancel() } content: { Line("Stop waiting", 11, .medium) }
                .padding(.top, 8)
        }
    }
}

/// One of the two ways to sign in.
private struct WayRow: View {
    let name: String
    let icon: Glyph
    let isWhite: Bool
    var badge: String?
    /// The user is at it.
    let isUnderway: Bool
    let start: @MainActor () -> Void

    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let ink: Color = isWhite ? .black : .white
        Press(name, radius: 8, ring: .own) {
            if !isUnderway { start() }
        } content: { isHovered in
            let isLit = isHovered && !isUnderway
            let back = isWhite ? (isLit ? rgb(0xf1f1f1) : .white) : isLit ? rgb(0x111111) : .black
            let edge = isWhite ? (isLit ? 0.16 : 0.08) : isLit ? 0.22 : 0.12
            Line(name, 13, .semibold)
                .foregroundStyle(ink)
                .frame(maxWidth: .infinity)
                .frame(height: 40)
                .padding(.horizontal, 14)
                .overlay(alignment: .leading) {
                    Group {
                        if isUnderway {
                            Loader(size: 14, stroke: 2, color: ink)
                        } else {
                            Icon(icon, 14).foregroundStyle(ink)
                        }
                    }
                    .padding(.leading, 14)
                }
                .overlay(alignment: .trailing) {
                    if let badge {
                        Line(badge.uppercased(), 10, spacing: 0.04)
                            .foregroundStyle(ink.opacity(isWhite ? 0.7 : 0.75))
                            .padding(.vertical, 3)
                            .padding(.horizontal, 7)
                            .background(box(4).fill(ink.opacity(isWhite ? 0.06 : 0.1)))
                            .padding(.trailing, 11)
                    }
                }
                .background(box(8).fill(back))
                .overlay(box(8).strokeBorder(ink.opacity(edge), lineWidth: 1))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
        }
        .opacity(isEnabled ? 1 : 0.55)
    }
}

/// The accounts and organizations that Fleetify's app is installed on.
private struct Organizations: View {
    let gitHub: GitHubModel
    let all: [GitHubOrganization]
    let canAdd: Bool

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Over(all.isEmpty ? "Installed on" : "Installed on · \(all.count)")
                Spacer(minLength: 0)
                SmallButton("Add organization") {
                    gitHub.core.addOrganization()
                } content: {
                    Icon(.plus, 12)
                    Line("Add organization", 11, .medium)
                }
                .disabled(!canAdd)
            }
            if all.isEmpty {
                Paragraph("No organizations yet. Add one to grant Fleetify access to its repos.", 11.5)
                    .foregroundStyle(look.low)
            } else {
                VStack(spacing: 6) { ForEach(all, id: \.id) { row($0) } }
            }
        }
    }

    private func row(_ organization: GitHubOrganization) -> some View {
        HStack(spacing: 9) {
            picture(of: organization)
            Line(organization.name, 12.5)
                .foregroundStyle(look.high)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            Line(organization.badge.uppercased(), 10, .semibold, spacing: 0.04)
                .foregroundStyle(look.dim)
                .padding(.vertical, 2)
                .padding(.horizontal, 6)
                .background(box(4).fill(look.srf2))
                .fixedSize()
            Press("Manage on GitHub", radius: 5, ring: .own, hint: "Manage on GitHub") {
                openPage(organization.page)
            } content: { _ in
                Icon(.externalLink, 11)
                    .foregroundStyle(look.low)
                    .frame(width: 22, height: 22)
                    .onCard(radius: 5, .clear, line: look.line)
            }
        }
        .padding(.vertical, 7)
        .padding(.horizontal, 10)
        .onCard(radius: 8, look.srf, line: look.line)
    }

    @ViewBuilder
    private func picture(of organization: GitHubOrganization) -> some View {
        if let address = organization.picture {
            Group {
                if let picture = gitHub.pictures[address] {
                    Image(nsImage: picture)
                        .resizable()
                        .clipShape(box(organization.isOrganization ? 4 : 10))
                } else {
                    Icon(.github, 16).foregroundStyle(look.dim)
                }
            }
            .frame(width: 20, height: 20)
            .onAppear { gitHub.load(address) }
        } else {
            Icon(.github, 16).foregroundStyle(look.dim)
        }
    }
}

/// What is over a part, in capitals.
private struct Over: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Line(text.uppercased(), 11, spacing: 0.6 / 11).foregroundStyle(look.dim)
    }
}

/// A small button with an outline.
private struct SmallButton<Content: View>: View {
    let name: String
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, action: @escaping @MainActor () -> Void, @ViewBuilder content: () -> Content) {
        self.name = name
        self.action = action
        self.content = content()
    }

    var body: some View {
        Press(name, radius: 5, ring: .own, action: action) { _ in
            HStack(spacing: 5) { content }
                .foregroundStyle(look.low)
                .padding(.horizontal, 9)
                .frame(height: 22)
                .onCard(radius: 5, .clear, line: look.line)
        }
        .fixedSize()
    }
}

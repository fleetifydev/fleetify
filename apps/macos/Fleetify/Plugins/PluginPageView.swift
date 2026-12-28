import FleetifyCore
import SwiftUI

/// The page of one plugin (`marketplace/detail/`).
struct PluginPageView: View {
    let app: AppModel
    let plugins: PluginsModel
    let page: PluginPageModel

    @Environment(\.look) private var look

    var body: some View {
        PluginColumn(widest: 920, beside: 24, below: 40, comesFrom: 6) {
            Press("Back to Plugins", radius: 5, ring: .own) {
                plugins.goBack()
            } content: { isHovered in
                HStack(spacing: 6) {
                    Icon(.arrowLeft, 13)
                    Line("Back to Plugins", 12.5, .medium)
                }
                .foregroundStyle(isHovered ? look.high : look.med)
                .padding(EdgeInsets(top: 5, leading: 6, bottom: 5, trailing: 8))
                .background(box(5).fill(look.srf.opacity(isHovered ? 1 : 0)))
                .moves(Motion.Easing.ease.animation(0.08), with: isHovered)
            }
            .padding(.bottom, 16)
            if let about = page.look.about {
                PluginHead(app: app, plugins: plugins, page: page, about: about).padding(.bottom, 18)
                tabs.padding(.bottom, 14)
                HStack(alignment: .top, spacing: 18) {
                    content(about).frame(minWidth: 0, maxWidth: .infinity, alignment: .topLeading)
                    PluginInfoCard(info: about.info)
                }
                PluginNotices(plugins: plugins)
            } else if let why = page.look.missing {
                Paragraph(why, 12.5).foregroundStyle(settingsRed).padding(.top, 16).padding(.horizontal, 24)
            } else {
                HStack(spacing: 8) {
                    Loader(size: 13, stroke: 2, color: look.low)
                    Line("Loading…", 12.5).foregroundStyle(look.low)
                }
                .frame(maxWidth: .infinity)
                .padding(60)
            }
        }
    }

    private var tabs: some View {
        HStack(spacing: 2) {
            ForEach(PluginTab.allCases, id: \.self) { tab in
                let isOn = page.tab == tab
                let skin = PluginSkin.quiet(look.med, look, isOn: isOn, hasEdge: false, radius: 5)
                PluginButton(name: tab.rawValue, skin: skin, above: 5, beside: 10) {
                    page.tab = tab
                } content: {
                    Line(tab.rawValue, 12, isOn ? .medium : .regular)
                }
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
        .padding(.leading, 1)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder
    private func content(_ about: PluginAbout) -> some View {
        switch page.tab {
        case .overview:
            if let readme = about.readme {
                PluginPaper { PluginProse(page: page, text: readme) }.selectsTexts()
            } else {
                PluginNote(about.what, look.med, leading: 1.6, above: 13, beside: 14)
            }
        case .components: PluginComponents(agents: about.agents)
        case .scopes: PluginScopes(install: about.install)
        case .settings:
            if let install = about.install {
                VStack(alignment: .leading, spacing: 16) {
                    updates(install)
                    if let secrets = page.secrets { PluginSecretsEditor(secrets: secrets) }
                }
            } else {
                PluginNote("Install this plugin to manage its secrets + scope.", look.low)
            }
        case .changelog: PluginChangelogView(page: page, changelog: about.changelog)
        }
    }

    /// Whether the plugin is updated without asking.
    private func updates(_ install: PluginInstallLook) -> some View {
        let says = "Auto-update this plugin (safe updates apply automatically)"
        return Press(says, radius: 2.5, ring: .own) {
            page.turnUpdates(of: install)
        } content: { _ in
            HStack(spacing: 8) {
                TickBox(isOn: install.updatesItself)
                Line(says, 12.5).foregroundStyle(look.med)
            }
        }
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(install.updatesItself ? "On" : "Off")
    }
}

// MARK: Its head

/// A plugin's name, who makes it, what it is, and what the user can do with it.
private struct PluginHead: View {
    let app: AppModel
    let plugins: PluginsModel
    let page: PluginPageModel
    let about: PluginAbout

    /// How wide the reason is at the most that something failed for.
    private static let why: CGFloat = 260

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 16) {
            PluginTile(address: about.icon, size: 48, radius: 10, across: 31, mark: 19)
            VStack(alignment: .leading, spacing: 0) {
                name
                HStack(spacing: 6) {
                    Line("by \(about.author)", 12).foregroundStyle(look.dim)
                    Line("·", 12).foregroundStyle(look.ghost)
                    Line(about.source, 12).foregroundStyle(about.isOfficial ? look.theme.color.official : look.dim)
                }
                .padding(.top, 4)
                Paragraph(about.what, 12.5, leading: 1.55).foregroundStyle(look.med).padding(.top, 8)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            VStack(alignment: .trailing, spacing: 6) { controls }
        }
        .padding(.vertical, 16)
        .padding(.horizontal, 18)
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
    }

    private var name: some View {
        HStack(spacing: 8) {
            Line(about.title, 18, .semibold, spacing: -0.1 / 18)
                .foregroundStyle(look.high)
                .accessibilityAddTraits(.isHeader)
            Line(about.version, 11.5, isCode: true).foregroundStyle(look.ghost).fixedSize()
            if about.isOfficial {
                Icon(.shieldCheck, 13, stroke: 2.2)
                    .foregroundStyle(look.theme.color.official)
                    .padding(.leading, -2)
                    .help("Fleetify Official — verified source")
            }
        }
    }

    @ViewBuilder private var controls: some View {
        if let install = about.install {
            if let update = install.update {
                MainButton("Update to v\(update)") { plugins.update(install.id) }
            }
            if let failure = install.failure { wrong(failure) }
            PluginServers(app: app, plugins: plugins, install: install)
            if !install.isKept {
                QuietButton("Uninstall", icon: .trash) { plugins.askToUninstall(install.id, install.title) }
            }
        } else if about.isSetUp {
            if let why = about.setUpFailure {
                MainButton("Retry") { page.core.setUp() }
                wrong(why)
            } else {
                MainButton("Setting up…") {}.disabled(true)
            }
        } else {
            MainButton("Get") { plugins.offerPage() }
        }
    }

    private func wrong(_ why: String) -> some View {
        Paragraph(why, 11.5)
            .multilineTextAlignment(.trailing)
            .foregroundStyle(settingsRed)
            .frame(maxWidth: Self.why, alignment: .trailing)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// The button that the page has the user press first.
private struct MainButton: View {
    let name: String
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    init(_ name: String, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.action = action
    }

    var body: some View {
        PluginButton(name: name, skin: .solid(7, look), above: 6, beside: 16, action: action) {
            Line(name, 12.5, .semibold)
        }
        .opacity(isEnabled ? 1 : 0.5)
    }
}

/// The other ones there.
private struct QuietButton: View {
    let name: String
    let icon: Glyph?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(_ name: String, icon: Glyph? = nil, action: @escaping @MainActor () -> Void) {
        self.name = name
        self.icon = icon
        self.action = action
    }

    var body: some View {
        PluginButton(name: name, skin: .outline(look.low, look.line, radius: 7), above: 6, beside: 12, action: action) {
            if let icon { Icon(icon, 11) }
            Line(name, 12, .medium)
        }
    }
}

// MARK: Its servers

extension ProviderStanding {
    /// The user is at it, in the browser.
    static func waits(_ text: String) -> Self { Self(tone: .pending, text: text, isBusy: true) }

    fileprivate static func of(_ tone: ProviderTone, _ text: String) -> Self {
        Self(tone: tone, text: text, isBusy: false)
    }
}

/// What connects a plugin's servers: a line for each.
private struct PluginServers: View {
    let app: AppModel
    let plugins: PluginsModel
    let install: PluginInstallLook

    var body: some View {
        if let why = install.serversError {
            HStack(spacing: 8) {
                StandingPill(standing: .of(.bad, "Couldn't check its connections"))
                QuietButton("Retry") { plugins.core.retryServers() }
            }
            .help(why)
        } else {
            ForEach(install.servers, id: \.name) { row($0) }
            ForEach(install.servers.filter { $0.error != nil }, id: \.name) { server in
                Paragraph(server.error ?? "", 11.5)
                    .multilineTextAlignment(.trailing)
                    .foregroundStyle(settingsRed)
                    .frame(maxWidth: 260, alignment: .trailing)
            }
        }
    }

    /// How a server stands, and what the user can do about it.
    @ViewBuilder
    private func row(_ server: PluginServer) -> some View {
        let hasMany = install.servers.count > 1
        let connect = hasMany ? "Connect \(server.name)" : "Connect"
        let standing: ProviderStanding? =
            switch server.connection {
            case .connected: .of(.good, hasMany ? "\(server.name) connected" : "Connected")
            case .unreachable: .of(.bad, hasMany ? "\(server.name): unreachable" : "Unreachable")
            case .checking, .signedOut: nil
            }
        if server.isGithub {
            HStack(spacing: 8) {
                if let standing { StandingPill(standing: standing) }
                if server.connection == .signedOut {
                    MainButton(connect) { app.connectGitHub(for: server.name) }
                } else {
                    QuietButton("Manage") { app.connectGitHub(for: server.name) }
                }
            }
        } else if server.isWaiting {
            HStack(spacing: 8) {
                StandingPill(standing: .waits("Waiting for the sign-in"))
                QuietButton("Cancel") { plugins.core.cancelSignIn(server: server.name) }
            }
        } else if server.connection == .signedOut {
            MainButton(connect) { plugins.connect(server.name) }.disabled(server.isBusy)
        } else if let standing {
            HStack(spacing: 8) {
                StandingPill(standing: standing)
                QuietButton("Disconnect") { plugins.core.signOut(server: server.name) }.disabled(server.isBusy)
            }
            .help(server.connection == .unreachable ? server.why ?? "" : "")
        } else {
            StandingPill(standing: .of(.pending, "Checking…"))
        }
    }
}

// MARK: Beside it

/// The card beside the page.
private struct PluginInfoCard: View {
    let info: PluginInfo

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let place = info.repository { row("Repository") { self.place(place) } }
            if let place = info.homepage { row("Homepage") { self.place(place) } }
            if let license = info.license { row("License") { words(license) } }
            row("Providers") { agents }
            if !info.tags.isEmpty { row("Tags") { tags } }
            if !info.secrets.isEmpty { row("Secrets") { secrets } }
            if let least = info.least { row("Requires Fleetify") { words("\(least)+") } }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(EdgeInsets(top: 14, leading: 14, bottom: 10, trailing: 14))
        .frame(width: 238)
        .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
    }

    private func row(_ name: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Line(name.uppercased(), 10.5, .semibold, spacing: 0.1).foregroundStyle(look.dim)
            content()
        }
        .foregroundStyle(look.med)
        .padding(.bottom, 12)
    }

    /// Text that breaks anywhere rather than leave the card.
    private func words(_ text: String, _ size: CGFloat = 12, _ color: Color? = nil) -> some View {
        RichText(
            content: RichContent(text, size, TextLook(color: color ?? look.med), leading: 1.5, wrap: .letters),
            isOnSurface: true
        )
    }

    @ViewBuilder
    private func place(_ place: PluginPlaceLink) -> some View {
        if let link = place.link {
            PluginLink(name: place.text, to: link) {
                // Letters of its own would take the press.
                Paragraph(place.text, 12, leading: 1.5).multilineTextAlignment(.leading)
                Icon(.externalLink, 10)
            }
        } else {
            words(place.text)
        }
    }

    private var agents: some View {
        Wrapped(gap: 6) {
            if info.agents.isEmpty { Line("—", 12).foregroundStyle(look.ghost) }
            ForEach(Array(info.agents.enumerated()), id: \.offset) { nth, agent in
                if nth > 0 { Line("·", 12).foregroundStyle(look.ghost) }
                HStack(spacing: 5) {
                    Logo(tool: agent.id, size: 12)
                    Line(agent.title, 12)
                }
            }
        }
    }

    private var tags: some View {
        Wrapped(gap: 4) {
            ForEach(Array(info.tags.enumerated()), id: \.offset) { _, tag in
                Line(tag, 11)
                    .foregroundStyle(look.low)
                    .padding(.vertical, 2)
                    .padding(.horizontal, 7)
                    .padding(1)
                    .background(Capsule().fill(look.srf))
                    .overlay(Capsule().strokeBorder(look.line, lineWidth: 1))
            }
        }
    }

    private var secrets: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(info.secrets, id: \.key) { secret in
                VStack(alignment: .leading, spacing: 2) {
                    let frame = TextFrame(fill: look.srf2, radius: 3, beside: 5, above: 1)
                    let key = TextLook(color: look.high, isCode: true, scale: 0.92, frame: frame)
                    RichText(
                        content: RichContent(
                            runs: [TextRun(text: secret.key, look: key)], size: 11.5, leading: 1.5, wrap: .letters
                        ),
                        isOnSurface: true
                    )
                    if !secret.label.isEmpty { words(secret.label, 11, look.dim) }
                }
            }
        }
        .padding(.bottom, 4)
    }
}

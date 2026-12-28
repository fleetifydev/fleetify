import FleetifyCore
import SwiftUI

// What a plugin's page shows under its tabs.

/// A card with a text in it.
struct PluginPaper<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        content
            .padding(.vertical, 16)
            .padding(.horizontal, 18)
            .frame(maxWidth: .infinity, alignment: .leading)
            .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
    }
}

/// A card that says what a plugin is, or why there is nothing in it.
struct PluginNote: View {
    let text: String
    let color: Color
    let leading: CGFloat
    let above: CGFloat
    let beside: CGFloat

    @Environment(\.look) private var look

    init(_ text: String, _ color: Color, leading: CGFloat = 1.55, above: CGFloat = 16, beside: CGFloat = 18) {
        self.text = text
        self.color = color
        self.leading = leading
        self.above = above
        self.beside = beside
    }

    var body: some View {
        Paragraph(text, 12.5, leading: leading)
            .foregroundStyle(color)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, above)
            .padding(.horizontal, beside)
            .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
    }
}

/// What each agent gets of the plugin.
struct PluginComponents: View {
    let agents: [PluginAgentRow]

    @Environment(\.look) private var look

    var body: some View {
        if agents.isEmpty {
            PluginNote("This plugin doesn't declare any components yet.", look.low)
        } else {
            PluginList {
                ForEach(Array(agents.enumerated()), id: \.offset) { nth, agent in
                    row(agent)
                    if nth + 1 < agents.count { look.line.frame(height: 1) }
                }
            }
        }
    }

    private func row(_ agent: PluginAgentRow) -> some View {
        HStack(spacing: 12) {
            HStack(spacing: 8) {
                if let id = agent.agent { Logo(tool: id, size: 18) } else {
                    Icon(.package, 16).foregroundStyle(look.dim)
                }
                Line(agent.title, 13, .medium).foregroundStyle(look.high)
            }
            .frame(minWidth: 152, alignment: .leading)
            .fixedSize()
            Wrapped(gap: 6, below: 3) {
                ForEach(Array(agent.amounts.enumerated()), id: \.offset) { nth, amount in
                    HStack(alignment: .firstTextBaseline, spacing: 0) {
                        Line(String(amount.count), 12, .semibold, isCode: true).foregroundStyle(look.med)
                        Line(" \(amount.name)", 12).foregroundStyle(look.dim)
                        if nth + 1 < agent.amounts.count {
                            Line("·", 12).foregroundStyle(look.ghost).padding(.leading, 6)
                        }
                    }
                }
            }
        }
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
    }
}

/// Where the plugin is active.
struct PluginScopes: View {
    let install: PluginInstallLook?

    @Environment(\.look) private var look

    var body: some View {
        if let install {
            if install.scopes.isEmpty {
                PluginNote(
                    """
                    No scopes recorded. An enabled plugin is active in every project: per-project scopes aren't \
                    enforced yet.
                    """, look.med
                )
            } else {
                PluginList {
                    ForEach(Array(install.scopes.enumerated()), id: \.offset) { nth, scope in
                        if nth > 0 { look.line.frame(height: 1) }
                        row(scope)
                    }
                    look.line.frame(height: 1)
                    Paragraph("Active in every project: per-project scopes are recorded but not enforced yet.", 11.5)
                        .foregroundStyle(look.dim)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.vertical, 10)
                        .padding(.horizontal, 14)
                        .background(look.srf)
                }
            }
        } else {
            PluginNote("Install this plugin first — scopes are layered on top of an active install.", look.low)
        }
    }

    private func row(_ scope: PluginScopeRow) -> some View {
        HStack(spacing: 12) {
            Line(scope.isAll ? "G" : "P", 10, .bold)
                .foregroundStyle(scope.isAll ? pluginGreen : look.dim)
                .frame(width: 18, height: 18)
                .onCard(
                    radius: 5, scope.isAll ? pluginGreen.opacity(0.14) : look.srf,
                    line: scope.isAll ? pluginGreen.opacity(0.4) : look.line
                )
            VStack(alignment: .leading, spacing: 2) {
                Line(scope.isAll ? "Global — all my projects" : "Project", 12.5, .medium, leading: 1.3)
                    .foregroundStyle(look.high)
                if scope.isAll {
                    Paragraph("Materialised once at the user tier; every Fleet session inherits it.", 11, leading: 1.4)
                        .foregroundStyle(look.dim)
                } else if let folder = scope.folder {
                    RichText(
                        content: RichContent(
                            folder, 11, TextLook(color: look.dim, isCode: true), leading: 1.4, wrap: .letters
                        ),
                        isOnSurface: true
                    )
                }
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 11)
        .padding(.horizontal, 14)
    }
}

// MARK: Secrets

struct PluginSecretsEditor: View {
    @Bindable var secrets: PluginSecretsModel

    @Environment(\.look) private var look

    var body: some View {
        if secrets.fields.isEmpty {
            PluginNote("This plugin has no configurable secrets.", look.low)
        } else {
            VStack(alignment: .leading, spacing: 14) {
                Paragraph(
                    """
                    Edit this plugin's secrets. Values are write-only — a stored secret is marked below; leave a \
                    field blank to keep it, or clear a stored one to remove it.
                    """, 12.5, leading: 1.6
                )
                .foregroundStyle(look.low)
                ForEach(secrets.fields, id: \.field.key) { secret in
                    PluginSecretInput(
                        secret: secret.field, isSaved: secret.isSet, isLit: false,
                        text: $secrets[secret: secret.field.key]
                    ) {}
                }
                HStack(spacing: 10) {
                    save
                    if let says = secrets.says { Paragraph(says, 11.5).foregroundStyle(look.low) }
                }
            }
        }
    }

    private var save: some View {
        let says = secrets.isSaving ? "Saving…" : "Save"
        let skin = secrets.isSaving
            ? PluginSkin.outline(look.dim, look.line, radius: 6) : PluginSkin.solid(6, look)
        return PluginButton(name: says, skin: skin, above: secrets.isSaving ? 4 : 5, beside: 14) {
            secrets.save()
        } content: {
            Line(says, 12, .semibold)
        }
        .disabled(secrets.isSaving)
    }
}

/// The field of a secret, under its name.
struct PluginSecretInput: View {
    let secret: PluginSecretField
    /// The user has given one before.
    var isSaved = false
    /// Its edge is stronger while it has the keyboard.
    var isLit = true
    @Binding var text: String
    let submit: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Line(secret.label, 12).foregroundStyle(look.med)
                if isSaved {
                    Line("saved", 10)
                        .foregroundStyle(pluginFresh)
                        .padding(.horizontal, 5)
                        .onCard(radius: 4, .clear, line: pluginFresh.opacity(0.4))
                }
                if let link = secret.link { GetLink(name: secret.label, to: link, isLit: isLit) }
            }
            PluginField(
                name: secret.label, hint: secret.key, isCode: true, isSecret: true, size: 12, above: 7, beside: 11,
                radius: 6, isLit: isLit, text: $text, submit: submit
            )
        }
    }
}

/// Leads to where the user gets a secret.
private struct GetLink: View {
    let name: String
    let to: String
    let isLit: Bool

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        PluginLink(name: "Get \(name)", to: to) {
            HStack(spacing: 3) {
                Line("Get", 11)
                Icon(.externalLink, 9)
            }
            .foregroundStyle(isHovered && isLit ? look.high : look.dim)
        }
        .hovers($isHovered)
    }
}

// MARK: Changelog

struct PluginChangelogView: View {
    let page: PluginPageModel
    let changelog: PluginChangelog

    @Environment(\.look) private var look

    var body: some View {
        switch changelog {
        case .none: PluginNote("No changelog published.", look.low)
        case .plain(let text): PluginPaper { PluginProse(page: page, text: text) }.selectsTexts()
        case .releases(let all):
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(all.enumerated()), id: \.offset) { nth, release in
                    if nth > 0 {
                        look.theme.color.border.sidebar.frame(height: 1).padding(.top, 18).padding(.bottom, 18)
                    }
                    ReleaseView(page: page, release: release).place(nth)
                }
            }
            .selectsTexts()
        }
    }
}

private struct ReleaseView: View {
    let page: PluginPageModel
    let release: PluginRelease

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                Line("v\(release.version)", 13.5, .semibold, spacing: 0.2 / 13.5, isCode: true)
                    .foregroundStyle(look.high)
                    .accessibilityAddTraits(.isHeader)
                if let date = release.date {
                    Line("·", 12).foregroundStyle(look.ghost)
                    Line(date, 12).foregroundStyle(look.dim)
                }
                Spacer(minLength: 0)
                if release.isInstalled {
                    HStack(spacing: 5) {
                        Circle().fill(look.theme.color.official).frame(width: 5, height: 5)
                        Line("Installed", 11).foregroundStyle(look.low)
                    }
                }
            }
            ForEach(Array(release.parts.enumerated()), id: \.offset) { nth, part in changes(part).place(nth) }
        }
    }

    private func changes(_ part: PluginChanges) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if let title = part.title {
                Line(title.uppercased(), 10.5, .semibold, spacing: 0.7 / 10.5)
                    .foregroundStyle(look.low)
                    .padding(.bottom, 6)
            }
            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(part.items.enumerated()), id: \.offset) { nth, item in
                    HStack(alignment: .top, spacing: 8) {
                        Line("–", 13, leading: 1.5).foregroundStyle(look.ghost).frame(width: 8, alignment: .leading)
                        PluginProse(page: page, text: item, leading: 1.5)
                    }
                    .place(nth)
                }
            }
        }
    }
}

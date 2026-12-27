import FleetifyCore
import SwiftUI

/// The dialog that is open over the page of the plugins, if one is.
struct PluginDialogs: View {
    let plugins: PluginsModel

    var body: some View {
        if let form = plugins.form {
            Group {
                if let form = form as? PluginInstallForm {
                    PluginSheet(width: 480, gap: 18, beside: form.pressedBeside) { InstallParts(form: form) }
                } else if let form = form as? PluginUninstallForm {
                    PluginSheet(width: 460, gap: 18, beside: form.pressedBeside) { UninstallParts(form: form) }
                } else if let form = form as? PluginSourceForm {
                    PluginSheet(width: 460, gap: 16, beside: form.pressedBeside) { SourceParts(form: form) }
                }
            }
            .id(ObjectIdentifier(form))
        } else if let review = plugins.review {
            PluginSheet(width: 480, gap: 14, comesIn: false, beside: { plugins.refuse(review) }) {
                ReviewParts(plugins: plugins, review: review)
            }
        }
    }
}

/// The frame of such a dialog, on what darkens the page alone.
private struct PluginSheet<Content: View>: View {
    let width: CGFloat
    let gap: CGFloat
    /// It is seen to come.
    var comesIn = true
    let beside: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        if comesIn {
            ZStack {
                scrim.comesIn(Motion.Easing.easeOut.animation(0.16))
                panel.comesIn(Motion.Easing.arrive.animation(0.22), from: CGSize(width: 0, height: 8))
            }
            .modifier(Modal())
        } else {
            ZStack {
                scrim
                panel
            }
            .modifier(Modal())
        }
    }

    private var scrim: some View {
        Color.black.opacity(0.55)
            .contentShape(Rectangle())
            .onTapGesture { beside() }
            .accessibilityHidden(true)
    }

    private var panel: some View {
        GeometryReader { page in
            AtMost(height: page.size.height * 0.85 - 2) {
                VStack(alignment: .leading, spacing: gap) { content }.padding(21)
            }
            .frame(maxWidth: width - 2)
            .onCard(radius: 12, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
            .shadows(
                [
                    TokenShadow(.black.opacity(0.45), y: 20, blur: 50),
                    TokenShadow(.black.opacity(0.25), y: 4, blur: 12),
                ],
                radius: 12
            )
            // A press on the dialog isn't one on what is around it.
            .contentShape(box(12))
            .onTapGesture {}
            .padding(20)
            .frame(width: page.size.width, height: page.size.height)
        }
    }
}

private struct Modal: ViewModifier {
    func body(content: Content) -> some View {
        content.accessibilityElement(children: .contain).accessibilityAddTraits(.isModal)
    }
}

/// The first line of a dialog: what it is about, and its cross.
private struct SheetHead<Below: View>: View {
    let title: String
    var version: String?
    let form: PluginForm
    @ViewBuilder let below: Below

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    SheetTitle(title)
                    if let version { Line(version, 11, isCode: true).foregroundStyle(look.ghost).fixedSize() }
                }
                below
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            PluginButton(
                name: "Close", skin: .quiet(look.dim, look, hasEdge: false, radius: 5), above: 5, beside: 5
            ) {
                form.close()
            } content: {
                Icon(.x, 14)
            }
        }
    }
}

private struct SheetTitle: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Line(text, 16, .semibold, spacing: -0.01).foregroundStyle(look.high).accessibilityAddTraits(.isHeader)
    }
}

/// The buttons at the end of a dialog. `says` is what the second one does.
private struct SheetButtons: View {
    let says: String
    var can = true
    var isDangerous = false
    let close: @MainActor () -> Void
    let agree: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            PluginButton(name: "Cancel", skin: .quiet(look.med, look), above: 7, beside: 14, action: close) {
                Line("Cancel", 12, .medium)
            }
            let skin = isDangerous
                ? PluginSkin.glassy(rgb(0xdc2626), .white)
                : .glassy(look.high, look.theme.color.surface.card)
            // As high as the one beside it, which has an edge.
            PluginButton(name: says, skin: skin, above: 8, beside: 18, action: agree) { Line(says, 12, .semibold) }
                .disabled(!can)
                .opacity(can ? 1 : 0.55)
        }
        .padding(.top, 2)
    }
}

/// The one thing there is to choose, chosen.
private struct OnlyChoice: View {
    let name: String
    let about: String

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            ZStack {
                Circle().strokeBorder(look.high, lineWidth: 1)
                Circle().fill(look.high).frame(width: 8, height: 8)
            }
            .frame(width: 13, height: 13)
            .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Line(name, 12.5, .medium, leading: 1.3).foregroundStyle(look.high)
                Line(about, 11).foregroundStyle(look.dim)
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 9)
        .padding(.horizontal, 11)
        .onCard(radius: 7, look.srf, line: look.line)
    }
}

/// A field of these dialogs, whose edge is stronger while it has the keyboard.
private struct SheetField: View {
    let name: String
    var hint = ""
    var isCode = false
    var isSecret = false
    var size: CGFloat = 12.5
    var above: CGFloat = 8
    var beside: CGFloat = 12
    var radius: CGFloat = 7
    var startsFocused = false
    @Binding var text: String
    let submit: @MainActor () -> Void

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let prompt = Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5))
        Group {
            if isSecret {
                SecureField("", text: $text, prompt: prompt)
            } else {
                TextField("", text: $text, prompt: prompt)
            }
        }
        .textFieldStyle(.plain)
        .font(isCode ? .code(size) : .geist(size))
        .foregroundStyle(look.high)
        .tint(look.high)
        .focused($isFocused)
        .onSubmit { submit() }
        .accessibilityLabel(name)
        .frame(height: size * Typography.Body.leading)
        .padding(.vertical, above)
        .padding(.horizontal, beside)
        .onCard(radius: radius, look.srf, line: isFocused ? look.line : look.theme.color.border.sidebar)
        .contentShape(Rectangle())
        .onTapGesture { isFocused = true }
        .onAppear { if startsFocused { isFocused = true } }
    }
}

// MARK: Installing

private struct InstallParts: View {
    @Bindable var form: PluginInstallForm

    @Environment(\.look) private var look

    var body: some View {
        let about = form.look
        SheetHead(title: "Install \(about.title)", version: about.version, form: form) {
            HStack(spacing: 8) {
                Line("by \(about.author)", 11)
                Line("·", 11).foregroundStyle(look.ghost)
                HStack(spacing: 3) {
                    if about.isOfficial { Icon(.shieldCheck, 11) }
                    Line(about.source, 11)
                }
                .foregroundStyle(about.isOfficial ? pluginGreen : look.dim)
            }
            .foregroundStyle(look.dim)
        }
        if !about.promises.isEmpty {
            part("This will add to your Fleet") {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(about.promises, id: \.self) { Line($0, 12.5, leading: 1.7) }
                }
                .foregroundStyle(look.high)
                .padding(.leading, 18)
            }
        }
        if let found = form.found { FoundBox(found: found) }
        if !about.secrets.isEmpty {
            part("Required secrets") {
                VStack(alignment: .leading, spacing: 10) { ForEach(about.secrets, id: \.key) { secret($0) } }
            }
        }
        part("Activate for") {
            OnlyChoice(
                name: "All my projects", about: "Every Fleet session, including projects you haven't opened yet"
            )
        }
        if let error = form.error { PluginWrong(why: error) }
        SheetButtons(
            says: form.isBusy ? "Installing…" : form.found == nil ? "Install" : "Install anyway", can: !form.isBusy,
            close: form.close, agree: form.install
        )
    }

    private func part(_ name: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            PluginCaption(name)
            content()
        }
    }

    private func secret(_ secret: PluginSecretField) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 6) {
                Line(secret.label, 12).foregroundStyle(look.med)
                if let link = secret.link { GetLink(name: secret.label, to: link) }
            }
            SheetField(
                name: secret.label, hint: secret.key, isCode: true, isSecret: true, size: 12, above: 7, beside: 11,
                radius: 6,
                text: $form[secret: secret.key], submit: form.install
            )
        }
    }
}

/// Leads to where the user gets a secret.
private struct GetLink: View {
    let name: String
    let to: String

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        PluginLink(name: "Get \(name)", to: to) {
            HStack(spacing: 3) {
                Line("Get", 11)
                Icon(.externalLink, 9)
            }
            .foregroundStyle(isHovered ? look.high : look.dim)
        }
        .hovers($isHovered)
    }
}

/// The warning, what there is more of, and all that is really in there.
private struct FoundBox: View {
    let found: PluginFound

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Icon(.triangleAlert, 13)
                Line("It ships more than its listing shows", 12, .semibold)
            }
            .foregroundStyle(pluginCaution)
            points { ForEach(found.excess, id: \.self) { Line($0, 12, leading: 1.6) } }.foregroundStyle(look.med)
            Line("It installs exactly this:", 12).foregroundStyle(look.dim)
            if !found.servers.isEmpty {
                section("MCP servers") {
                    ForEach(Array(found.servers.enumerated()), id: \.offset) { _, server in
                        HStack(alignment: .top, spacing: 7) {
                            Line(server.name, 12, isCode: true, leading: 1.6).fixedSize()
                            Text(verbatim: server.what)
                                .font(.code(12))
                                .foregroundStyle(look.dim)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        ForEach(server.notes, id: \.self) { note in
                            Paragraph(note, 11, leading: 1.6).foregroundStyle(look.dim)
                        }
                    }
                }
            }
            ForEach(found.rest, id: \.kind) { rest in
                section(rest.kind) {
                    ForEach(rest.names, id: \.self) { name in
                        Text(verbatim: name).font(.code(12)).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .foregroundStyle(look.high)
        .frame(maxWidth: .infinity, alignment: .leading)
        .modifier(PluginCautionBox(above: 10))
    }

    private func points(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 0) { content() }.padding(.leading, 18)
    }

    private func section(_ name: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            PluginCaption(name)
            points(content)
        }
    }
}

// MARK: The others

private struct UninstallParts: View {
    let form: PluginUninstallForm

    @Environment(\.look) private var look

    var body: some View {
        SheetHead(title: "Uninstall \(form.title)", form: form) {
            Paragraph("Choose what to remove. Other scopes stay active unless you pick \"Everywhere\".", 11)
                .foregroundStyle(look.dim)
        }
        OnlyChoice(name: "Everywhere", about: "Full uninstall — every scope, every file")
        PluginWrong(why: "Removes the plugin completely — files, hook entries, every scope.", size: 11.5)
        if let error = form.error { PluginWrong(why: error) }
        SheetButtons(
            says: form.isBusy ? "Removing…" : "Remove", can: !form.isBusy, isDangerous: true, close: form.close,
            agree: form.uninstall
        )
    }
}

private struct SourceParts: View {
    @Bindable var form: PluginSourceForm

    @Environment(\.look) private var look

    var body: some View {
        SheetHead(title: "Add a plugin source", form: form) {}
        Paragraph(
            """
            Paste a GitHub repository URL. Fleet auto-detects whether it's a multi-plugin catalog or a single-plugin \
            repo and adds it to your sources.
            """, 11.5, leading: 1.55
        )
        .foregroundStyle(look.dim)
        field("GitHub repo URL") {
            SheetField(
                name: "GitHub repo URL", hint: "https://github.com/owner/repo", isCode: true, startsFocused: true,
                text: $form.repository, submit: form.add
            )
        }
        field("Display name (optional)") {
            SheetField(
                name: "Display name (optional)", hint: "Defaults to the repository's name", text: $form.name,
                submit: form.add
            )
        }
        if let error = form.error { PluginWrong(why: error) }
        SheetButtons(
            says: form.isBusy ? "Adding…" : "Add", can: !form.isBusy && form.isReady, close: form.close,
            agree: form.add
        )
    }

    private func field(_ name: String, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            PluginCaption(name)
            content()
        }
    }
}

/// An update that brings more than it says.
private struct ReviewParts: View {
    let plugins: PluginsModel
    let review: PluginUpdateReview

    var body: some View {
        SheetTitle("Review update to \(review.id)")
        FoundBox(found: review.found)
        if let failure = review.failure {
            Paragraph(failure, 12).foregroundStyle(settingsRed)
        }
        SheetButtons(says: review.isUpdating ? "Updating…" : "Update anyway", can: !review.isUpdating) {
            plugins.refuse(review)
        } agree: {
            plugins.agree(to: review)
        }
    }
}

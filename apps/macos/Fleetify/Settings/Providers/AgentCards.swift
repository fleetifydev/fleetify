import FleetifyCore
import SwiftUI

/// The agents that run as programs (`agents-section.tsx`).
struct AgentCardsView: View {
    let app: AppModel
    let agents: AgentCards

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if agents.isThere {
                HStack(spacing: 8) {
                    SettingHeading("CLI Agents").padding(.bottom, -10)
                    if agents.isLooking { Loader(size: 11, stroke: 2, color: look.dim) }
                }
                .padding(.top, 4)
                .padding(.bottom, 10)
                if agents.hasFailed { failed }
                ForEach(agents.cards) { AgentCardView(app: app, card: $0, isLooking: agents.isLooking) }
                Footnote(
                    """
                    Install buttons run npm install -g in the background. The Copy icon next to each command lets you \
                    run it manually instead.
                    """
                )
            } else {
                HStack(spacing: 8) {
                    Loader(size: 14, stroke: 2, color: look.low)
                    Line("Loading agents…", 13).foregroundStyle(look.low)
                }
                .padding(.vertical, 20)
            }
        }
        .task { await agents.follow() }
    }

    private var failed: some View {
        HStack(spacing: 8) {
            Paragraph("Couldn't check which agents are installed and signed in.", 12).foregroundStyle(look.med)
            SettingButton("Retry", .still(look), radius: 6, beside: 9, above: 3) {
                agents.lookAgain()
            } content: {
                Icon(.rotate, 11)
                Line("Retry", 12)
            }
        }
        .padding(.bottom, 10)
    }
}

/// One of them (`agents/agent-card.tsx`).
private struct AgentCardView: View {
    let app: AppModel
    @Bindable var card: AgentCard
    let isLooking: Bool

    private static let wide = PrimaryCardButton.Shape(above: 8, faded: 0.6, gap: 8, isWide: true)
    private static let setup = PrimaryCardButton.Shape(
        above: 8, beside: 12, radius: 6, faded: 0.6, weight: .medium, isWide: true
    )
    private static let python = "https://www.python.org/downloads/"
    private static let studio = "https://aistudio.google.com/apikey"

    @Environment(\.look) private var look

    private var tile: AgentTile { card.tile }

    var body: some View {
        ProviderCardFrame(isOpen: card.isOpen, gap: 12, above: 10) {
            CardHeader(
                tool: tile.id,
                name: tile.name,
                about: "CLI agent",
                isDefault: tile.isDefault,
                standing: tile.standing,
                isOpen: card.isOpen,
                toggle: HeaderSwitch(isOn: tile.isOn) { card.enable($0) }
            ) { card.turn() }
        } content: {
            if !tile.isInstalled {
                if tile.isPackage { setup } else if let command = tile.installCommand { install(command) }
            } else {
                if tile.isPackage {
                    if !tile.isSignedIn || card.replacesKey { key }
                } else {
                    if let accounts = card.accounts { AccountRows(app: app, list: accounts) }
                    if !tile.isSignedIn, tile.login != nil { signIn }
                }
                if tile.isSignedIn, !card.replacesKey { ready }
                if tile.isOn, tile.isSignedIn {
                    DefaultRow(isDefault: tile.isDefault, isAgent: true) { card.makeDefault() }.padding(.top, 4)
                }
            }
            CardButton.ghost("Refresh status", look) { card.refresh() }
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
    }

    // MARK: Installing it

    private func install(_ command: String) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            PartTitle("Install").padding(.bottom, 6)
            CommandBox(name: "Copy the install command", command: command)
            installs("Install", Self.wide).padding(.top, 8)
            if let error = card.installError { WentWrong(error).padding(.top, 6) }
        }
    }

    private func installs(_ name: String, _ shape: PrimaryCardButton.Shape) -> some View {
        PrimaryCardButton(name: name, shape: shape, isBusy: card.isInstalling, busy: "Installing…") {
            card.install()
        }
        .disabled(card.isInstalling)
    }

    /// The package runs on Python, which has to be there first.
    @ViewBuilder private var setup: some View {
        if let python = card.python {
            if python.isInstalled {
                VStack(alignment: .leading, spacing: 6) {
                    MixedText(
                        size: 11.5,
                        color: look.dim,
                        scale: 11 / 11.5,
                        parts: [
                            .plain("Python \(python.version) detected. Setup installs "),
                            .code("google-antigravity"), .plain(" into your user site-packages."),
                        ]
                    )
                    installs("Setup", Self.setup)
                    if let error = card.installError { WentWrong(error) }
                }
            } else {
                pythonFirst
            }
        }
    }

    private var pythonFirst: some View {
        VStack(alignment: .leading, spacing: 8) {
            Line("⚠ Python required", 11, .medium)
                .foregroundStyle(settingsRed)
                .padding(.vertical, 4)
                .padding(.horizontal, 8)
                .background(Capsule().fill(settingsRed.opacity(0.12)))
                .fixedSize()
            Paragraph(
                "The Antigravity SDK runs on a Python sidecar. Install Python 3.10+ first, then click Setup.", 11.5
            )
            .foregroundStyle(look.dim)
            let tones = Tones(Tones.Tone(text: linkBlue, fill: .clear, edge: look.line))
            SettingButton("Download Python", tones, radius: 6, above: 8, gap: 6) {
                openPage(Self.python)
            } content: {
                Line("Download Python", 12, .medium)
                Icon(.externalLink, 11)
            }
            .accessibilityAddTraits(.isLink)
        }
    }

    // MARK: Signing in

    /// Where the package's key goes.
    private var key: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                Icon(.keyRound, 12).foregroundStyle(look.high)
                PartTitle("Gemini API key")
            }
            .padding(.bottom, 6)
            HStack(spacing: 8) {
                BoxedField(
                    name: "Gemini API key",
                    hint: "AIza…",
                    shape: BoxedField.Shape(radius: 6, above: 8, size: 12),
                    isSecret: true,
                    text: $card.key
                ) { card.saveKey() }
                PrimaryCardButton(
                    name: "Save",
                    shape: PrimaryCardButton.Shape(above: 8, faded: 0.55),
                    iconSize: 11,
                    isBusy: card.isSaving,
                    busy: ""
                ) { card.saveKey() }
                .disabled(!card.canSaveKey)
            }
            .levelRow()
            .padding(.bottom, 6)
            HStack(spacing: 4) {
                PageLink("Get a key from Google AI Studio", 11, to: Self.studio)
                Spacer(minLength: 0)
                Line("Stored in Keychain", 11).foregroundStyle(look.dim)
            }
            if let error = card.keyError { WentWrong(error).padding(.top, 6) }
        }
    }

    private var signIn: some View {
        let takesKey = tile.login == .providerKey
        return VStack(alignment: .leading, spacing: 0) {
            PartTitle(takesKey ? "Connect a model provider" : "Sign in").padding(.bottom, 8)
            way
            if tile.login != .command, !isRunning(card.signIn), let command = tile.loginCommand {
                Paragraph(
                    takesKey
                        ? "For other providers, run this in your own terminal:" : "Or run this in your own terminal:",
                    11
                )
                .foregroundStyle(look.dim)
                .padding(.top, 10)
                .padding(.bottom, 6)
                CommandBox(name: "Copy the sign-in command", command: command, icon: .terminal)
                Paragraph("Fleetify checks again when you come back to this window.", 11)
                    .foregroundStyle(look.dim)
                    .padding(.top, 6)
            }
        }
    }

    @ViewBuilder private var way: some View {
        if tile.login == .providerKey {
            if let form = card.keyForm { KeyFormView(app: app, form: form, name: tile.name) }
        } else if tile.login == .command {
            CommandSignIn(
                name: tile.name, command: tile.loginCommand ?? "", typed: tile.typedToSignIn, isChecking: isLooking
            ) { card.refresh() }
        } else if let signIn = card.signIn, signIn.phase != .cancelled {
            SignInPanel(signIn: signIn, name: tile.name) {
                card.startSignIn()
            } cancel: {
                card.cancelSignIn()
            } send: {
                card.send(code: $0)
            }
        } else {
            PrimaryCardButton(name: "Sign in to \(tile.name)", shape: Self.wide, icon: .logIn) { card.startSignIn() }
        }
    }

    private var ready: some View {
        let says =
            "Ready to use. Pick this agent from the chat composer's tool chip or the New Agent dialog."
        let more: [MixedText.Part] =
            if !tile.needsSignIn, let command = tile.loginCommand {
                [
                    .plain(" Its free models need no sign-in; to add a paid provider, run "), .code(command),
                    .plain(" in your terminal."),
                ]
            } else { [] }
        return HStack(spacing: 12) {
            MixedText(size: 11.5, color: look.low, parts: [.plain(says)] + more)
                .frame(maxWidth: .infinity, alignment: .leading)
            if tile.isPackage {
                let tones = Tones(Tones.Tone(text: look.med, fill: look.srf, edge: look.line))
                SettingButton("Replace key", tones, radius: 8, gap: 6) {
                    card.replaceKey()
                } content: {
                    Icon(.keyRound, 10)
                    Line("Replace key", 11, .medium)
                }
            }
        }
    }
}

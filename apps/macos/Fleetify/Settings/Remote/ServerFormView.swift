import FleetifyCore
import SwiftUI

/// What a server is added or changed with, over the settings
/// (`settings/remote/connection-dialog.tsx`).
struct ServerFormView: View {
    let app: AppModel
    @Bindable var form: ServerFormModel
    /// How high the window is.
    let window: CGFloat

    private static let field = BoxedField.Shape(radius: 8, beside: 11, isCode: false, isFlat: true, isLit: true)
    private static let hosts = ChoiceShape(
        above: 7, before: 11, after: 30, radius: 8, size: 12.5, arrow: 10, mark: 14, isFlat: true, isWide: true,
        isLit: true
    )

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            // A press beside it doesn't throw away what was typed.
            Color.black.opacity(0.55).contentShape(Rectangle()).onTapGesture {}.accessibilityHidden(true)
            AtMost(height: window * 0.85 - 2) { content.padding(20) }
                .frame(maxWidth: 498)
                .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
                .shadows([TokenShadow(.black.opacity(0.4), y: 20, blur: 60)], radius: 12)
                .padding(20)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        // Nobody waits for the answer any more.
        .onDisappear { form.stopTest() }
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: 0) {
            title
            text("Name", "staging", $form.name, startsFocused: true)
            OneOf(
                name: "Server", options: form.choices.sources.map { ($0.source, $0.name) }, picked: form.filled.source
            ) { form.filled.source = $0 }
            switch form.filled.source {
            case .config:
                NamedPart("Host", hint: form.aboutHost) {
                    ChoiceField(app: app, choices: form.host, shape: Self.hosts)
                }
            case .typed: typed
            }
            text(
                "Default folder", "/home/ubuntu/app", $form.filled.folder,
                about: """
                    Where new sessions start. An absolute path on the server, such as /srv/app or \
                    C:\\work\\app.
                    """
            )
            sessions
            if let error = form.error {
                ErrorBox(why: error, beside: 10).padding(.top, -8).padding(.bottom, 14)
            }
            if let tested = form.tested {
                outcome(tested).padding(.top, -8).padding(.bottom, 14)
            }
            buttons
        }
    }

    private var title: some View {
        HStack(spacing: 0) {
            Line(form.title, 15, .semibold).foregroundStyle(look.high).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            ServerButton(
                "Close", .plain, .init(above: 5, beside: 5), icon: .x, iconSize: 15, says: nil, isFree: !form.isSaving
            ) { form.close() }
        }
        .padding(.bottom, 16)
    }

    private func text(
        _ name: String,
        _ hint: String,
        _ text: Binding<String>,
        about: String? = nil,
        startsFocused: Bool = false
    ) -> some View {
        NamedPart(name, hint: about) {
            BoxedField(name: name, hint: hint, shape: Self.field, startsFocused: startsFocused, text: text) {
                form.save()
            }
        }
    }

    /// Where the server is, where no config says so.
    @ViewBuilder private var typed: some View {
        text("Host", "staging.example.com", $form.filled.host)
        HStack(alignment: .top, spacing: 10) {
            text("User", "ubuntu", $form.filled.user)
            text("Port", "22", $form.filled.port).frame(width: 96)
        }
        text(
            "Key file", "~/.ssh/id_ed25519", $form.filled.keyFile,
            about: "Leave empty to use ssh-agent or your default key."
        )
    }

    /// What sessions do there.
    @ViewBuilder private var sessions: some View {
        Wrapped(gap: 24, below: 0) {
            OneOf(
                name: "New sessions", options: form.choices.modes.map { ($0.mode, $0.name) }, picked: form.filled.mode
            ) { form.filled.mode = $0 }
            OneOf(
                name: "Commands", options: form.choices.policies.map { ($0.policy, $0.name) },
                picked: form.filled.policy
            ) { form.filled.policy = $0 }
        }
        SettingCard {
            SwitchRow(
                "Send my API keys to this server",
                """
                Agents that aren't signed in on this server get your API key for them from this machine. \
                The key exists on the server while the agent runs. Leave off for shared servers.
                """,
                isOn: form.filled.sendsKeys,
                isLast: true
            ) { form.filled.sendsKeys.toggle() }
        }
    }

    /// `settings/remote/test-outcome.tsx`
    @ViewBuilder
    private func outcome(_ tested: ServerFormModel.Tested) -> some View {
        switch tested {
        case .reached(let says):
            HStack(spacing: 6) {
                Icon(.check, 13)
                Paragraph(says, 12)
            }
            .foregroundStyle(providerGreen)
        case .failed(let why, let output):
            VStack(alignment: .leading, spacing: 0) {
                Paragraph(why, 12).foregroundStyle(look.theme.color.error.text)
                if let output {
                    SshOutput(text: output, isOpen: form.showsOutput) { form.showsOutput.toggle() }
                }
            }
        }
    }

    private var buttons: some View {
        let test = "Test connection"
        return HStack(spacing: 8) {
            // As wide while it says that it goes on.
            ServerButton(
                test, .outline, .init(least: 128), iconSize: 13, says: form.isTesting ? "Testing…" : test,
                isBusy: form.isTesting, isFree: !form.isTesting
            ) { form.test() }
            Spacer(minLength: 0)
            ServerButton("Cancel", .plain, says: "Cancel", isFree: !form.isSaving) { form.close() }
            ServerButton("Save", .primary, says: form.isSaving ? "Saving…" : "Save", isFree: !form.isSaving) {
                form.save()
            }
        }
    }
}

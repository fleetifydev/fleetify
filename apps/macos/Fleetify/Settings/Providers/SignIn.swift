import FleetifyCore
import SwiftUI

/// A sign-in as it goes (`cli-login/cli-login-panel.tsx`).
struct SignInPanel: View {
    let signIn: AgentSignIn
    /// The agent's.
    let name: String
    let start: @MainActor () -> Void
    let cancel: @MainActor () -> Void
    let send: @MainActor (String) -> Void
    /// Leaves it to what it is in to say how far it is.
    var isQuiet = false

    /// What the page shows, as it is typed.
    @State private var code = ""
    @Environment(\.look) private var look

    var body: some View {
        switch signIn.phase {
        case .done:
            SignInLine {
                Icon(.check, 12)
                words("Signed in to \(name)" + (signIn.signedInAs.map { " as \($0)" } ?? ""))
            }
            .foregroundStyle(look.low)
        case .failed: ended(signIn.error ?? "The sign-in failed.")
        case .cancelled: ended("Sign-in cancelled.")
        case .starting: running("Starting sign-in…")
        case .checking: running("Checking the sign-in…")
        case .waiting: running("Finish signing in in your browser.")
        }
    }

    private func words(_ text: String) -> some View { Paragraph(text, 12, leading: 1.45) }

    private func ended(_ why: String) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(alignment: .top, spacing: 7) {
                Icon(.circleAlert, 12).padding(.top, 2)
                words(why)
            }
            .foregroundStyle(look.med)
            CardButton.slim("Try again", look, icon: .rotate, action: start)
        }
    }

    private func running(_ says: String) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            if !isQuiet {
                SignInLine {
                    Loader(size: 12, stroke: 2, color: look.med)
                    words(says)
                }
                .foregroundStyle(look.med)
            }
            if signIn.phase == .waiting { waiting }
            if signIn.phase != .checking { PlainPress("Cancel", action: cancel) }
        }
    }

    @ViewBuilder private var waiting: some View {
        if let page = signIn.page {
            Press("Browser didn’t open? Open the sign-in page", radius: 2, ring: .accent) {
                openPage(page)
            } content: { _ in
                HStack(spacing: 5) {
                    Line("Browser didn’t open? Open the sign-in page", 12)
                        .overlay(alignment: .bottom) {
                            Rectangle().fill(look.med).frame(height: 1).padding(.bottom, 1)
                        }
                    Icon(.externalLink, 11)
                }
                .foregroundStyle(look.med)
            }
            .fixedSize()
            .accessibilityAddTraits(.isLink)
        }
        if let code = signIn.code {
            HStack(spacing: 10) {
                Line("Confirm this code:", 11.5).foregroundStyle(look.dim)
                CodeChip(text: code, size: 13, weight: .semibold, spacing: 0.08, above: 2)
                CopyWords(text: code)
            }
            .fixedSize()
        }
        if signIn.wantsCode {
            if signIn.isCodeSent {
                Line("Code sent — finishing…", 11.5).foregroundStyle(look.dim)
            } else {
                paste
            }
        }
        if let error = signIn.error { WentWrong(error, 11.5) }
    }

    /// Where the code goes that the page shows.
    private var paste: some View {
        VStack(alignment: .leading, spacing: 4) {
            Line("If the page shows a code, paste it here:", 11.5).foregroundStyle(look.dim)
            HStack(spacing: 6) {
                BoxedField(
                    name: "Sign-in code",
                    hint: "",
                    shape: BoxedField.Shape(radius: 6, above: 5, beside: 8, size: 12, isFlat: true),
                    text: $code
                ) { submit() }
                .frame(width: 240)
                let canSubmit = !trimmed(code).isEmpty
                CardButton.slim("Submit", look) { submit() }
                    .disabled(!canSubmit)
                    .opacity(canSubmit ? 1 : 0.5)
            }
            .levelRow()
        }
    }

    private func submit() {
        let typed = trimmed(code)
        guard !typed.isEmpty else { return }
        send(typed)
        code = ""
    }
}

private struct SignInLine<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View { HStack(spacing: 7) { content } }
}

/// How to sign an agent in that does it in its own terminal app
/// (`cli-login/command-sign-in.tsx`).
struct CommandSignIn: View {
    let name: String
    let command: String
    /// What is typed there once it runs.
    let typed: String?
    let isChecking: Bool
    /// It was looked at, and the user isn't signed in yet.
    var isStillOut = false
    /// The button that has it looked at.
    var again = "I’ve signed in — check again"
    let check: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            let says = "\(name) signs in inside its own terminal app. Run this in a terminal"
            let then: [MixedText.Part] = typed.map { [.plain(", then type "), .typed($0)] } ?? []
            MixedText(size: 11.5, color: look.dim, parts: [.plain(says)] + then + [.plain(":")])
            HStack(spacing: 10) {
                CodeChip(text: command, size: 12, above: 3)
                CopyWords(text: command)
            }
            CardButton.slim(again, look, icon: .rotate, isBusy: isChecking, gap: 6, action: check)
            .disabled(isChecking)
            if isStillOut, !isChecking {
                Paragraph("\(name) still isn’t signed in. Finish in the terminal, then check again.", 11.5)
                    .foregroundStyle(look.dim)
            }
        }
    }
}

/// Takes the key of a provider that an agent is to use
/// (`cli-login/provider-key-form.tsx`).
struct KeyFormView: View {
    let app: AppModel
    @Bindable var form: KeyForm
    /// The agent's.
    let name: String

    private static let shape = ChoiceShape(above: 6, after: 26, radius: 6, size: 12, arrow: 8, isFlat: true)

    @Environment(\.look) private var look

    var body: some View {
        if form.provider.value == nil {
            Line("Loading \(name)’s providers…", 11.5).foregroundStyle(look.dim)
        } else {
            VStack(alignment: .leading, spacing: 6) {
                Paragraph("Pick the model provider \(name) should use and paste its API key.", 11.5)
                    .foregroundStyle(look.dim)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) {
                        provider
                        key
                        save
                    }
                    .levelRow()
                    VStack(alignment: .leading, spacing: 6) {
                        provider
                        HStack(spacing: 6) {
                            key
                            save
                        }
                        .levelRow()
                    }
                }
                if let error = form.error {
                    HStack(alignment: .top, spacing: 6) {
                        Icon(.circleAlert, 12).padding(.top, 1)
                        Paragraph(error, 11.5)
                    }
                    .foregroundStyle(look.dim)
                }
            }
        }
    }

    private var provider: some View { ChoiceField(app: app, choices: form.provider, shape: Self.shape) }

    private var key: some View {
        BoxedField(
            name: "API key",
            hint: "API key",
            shape: BoxedField.Shape(radius: 6, above: 6, beside: 9, size: 12, isFlat: true),
            isSecret: true,
            text: $form.key
        ) { form.save() }
        .frame(minWidth: 180, idealWidth: 180, maxWidth: .infinity)
    }

    private var save: some View {
        PrimaryCardButton(
            name: "Save",
            shape: PrimaryCardButton.Shape(above: 6, beside: 12, radius: 6, faded: 0.55, gap: 5),
            icon: .keyRound,
            iconSize: 11,
            isBusy: form.isBusy
        ) { form.save() }
        .disabled(!form.canSave)
    }
}

import FleetifyCore
import SwiftUI

/// Signs an agent in, whose turn stopped because it isn't signed in
/// (`components/chat/cli-login-card.tsx`).
struct AgentSignInCard: View {
    let card: SignInCard

    @Environment(AppModel.self) private var app
    @Environment(ChatModel.self) private var chat

    var body: some View { Kept(app: app, model: chat.signIn(card, core: app.core), card: card) }

    private struct Kept: View {
        let app: AppModel
        @Bindable var model: AgentSignInModel
        let card: SignInCard

        private static let button = PrimaryCardButton.Shape(above: 5, beside: 11, radius: 6)
        private static let keysPage = "Get a key from Google AI Studio"

        @Environment(\.look) private var look

        var body: some View {
            let folds = Motion.Easing.ease.animation(Double(signInTimes().foldsMs) / 1000)
            Unfold(isOpen: !model.isGone, height: folds, fade: folds) {
                Group { if model.card.isDone { done } else { waiting } }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 13)
                    .padding(.vertical, 11)
                    .onCard(radius: 10, look.srf, line: look.line)
                    .frame(maxWidth: 520)
                    .padding(.vertical, 6)
            }
            .onChange(of: card, initial: true) { model.take(card) }
            .task { await model.follow() }
        }

        private func head(_ says: String) -> some View {
            HStack(spacing: 8) {
                Logo(tool: card.agent, size: 15)
                Paragraph(says, Typography.Size.s13, .semibold).foregroundStyle(look.high)
            }
        }

        private func aside(_ says: String) -> some View {
            Paragraph(says, Typography.Size.s11_5, leading: 1.5).foregroundStyle(look.dim)
        }

        /// The user is signed in. The card says so while the message goes out.
        private var done: some View {
            HStack(spacing: 8) {
                head(signInDone(card: model.card, name: model.look.name))
                Spacer(minLength: 0)
                let green = rgb(0x30d158)
                Icon(.check, 11, stroke: 2.4)
                    .foregroundStyle(green)
                    .frame(width: 18, height: 18)
                    .background(Circle().fill(green.opacity(0.18)))
            }
        }

        private var waiting: some View {
            VStack(alignment: .leading, spacing: 9) {
                head(model.look.title)
                if let said = card.said, model.look.signIn?.phase != .failed {
                    aside("\(model.look.name) said: “\(said)”")
                }
                switch card.way {
                case .browser: inBrowser
                case .providerKey: KeyFormView(app: app, form: model.keys, name: model.look.name)
                case .geminiKey: geminiKey
                case .terminal:
                    CommandSignIn(
                        name: model.look.name, command: model.look.command, typed: model.look.typed,
                        isChecking: model.isChecking, isStillOut: model.isStillOut,
                        again: "I’ve signed in — send it again"
                    ) { model.check() }
                }
            }
        }

        /// The agent's own login, or the button that starts it again.
        @ViewBuilder private var inBrowser: some View {
            if let signIn = model.look.signIn {
                SignInPanel(signIn: signIn, name: model.look.name) {
                    model.start()
                } cancel: {
                    model.cancel()
                } send: {
                    model.send($0)
                }
                if signIn.phase == .failed { aside("You can also sign in from Settings → Providers.") }
            } else {
                PrimaryCardButton(
                    name: "Sign in to \(model.look.name)", shape: Self.button, icon: .logIn, iconSize: 11
                ) { model.start() }
            }
        }

        /// Takes a Gemini API key, and keeps it where the settings do.
        private var geminiKey: some View {
            VStack(alignment: .leading, spacing: 6) {
                HStack(spacing: 8) {
                    BoxedField(
                        name: "Gemini API key", hint: "AIza…",
                        shape: BoxedField.Shape(radius: 6, above: 6, beside: 9, size: 12, isFlat: true),
                        isSecret: true, text: $model.geminiKey
                    ) { model.saveGeminiKey() }
                    PrimaryCardButton(
                        name: "Save and continue", shape: saves, icon: .keyRound, iconSize: 11
                    ) { model.saveGeminiKey() }
                    .disabled(!model.canSave)
                }
                .levelRow()
                Press(Self.keysPage, radius: 2, ring: .accent) {
                    openPage(geminiKeysPage())
                } content: { _ in
                    HStack(spacing: 6) {
                        Line(Self.keysPage, Typography.Size.s12)
                        Icon(.externalLink, 11)
                    }
                    .foregroundStyle(look.med)
                }
                .fixedSize()
                .accessibilityAddTraits(.isLink)
                if let error = model.geminiError { aside("\(error) \(model.look.name) needs a valid key.") }
            }
        }

        private var saves: PrimaryCardButton.Shape {
            var shape = Self.button
            shape.faded = 0.55
            return shape
        }
    }
}

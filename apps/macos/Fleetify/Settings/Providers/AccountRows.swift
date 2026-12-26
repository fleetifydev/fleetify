import FleetifyCore
import SwiftUI

/// The accounts of an agent or a provider (`shared/accounts-manager.tsx`), and a
/// field to add another.
struct AccountRows: View {
    let app: AppModel
    @Bindable var list: AccountList

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Line("ACCOUNTS", 10.5, .semibold, spacing: 0.06)
                .foregroundStyle(look.dim)
                .padding(.top, 2)
                .accessibilityAddTraits(.isHeader)
            if let accounts = list.accounts {
                VStack(spacing: 4) {
                    ForEach(accounts, id: \.id) { AccountRowView(app: app, list: list, account: $0) }
                }
            } else {
                HStack(spacing: 6) {
                    Loader(size: 12, stroke: 2, color: look.dim)
                    Line("Loading…", 12).foregroundStyle(look.dim)
                }
            }
            if list.hasOneLogin {
                Paragraph(
                    "\(list.name) signs in inside its own terminal, so Fleetify uses its one login (System).", 11.5
                )
                .foregroundStyle(look.dim)
            } else {
                adding
            }
        }
    }

    private var adding: some View {
        HStack(spacing: 6) {
            BoxedField(
                name: "Another account",
                hint: list.isAgent ? "Add another login (e.g. Work)" : "Add another account (e.g. Personal)",
                shape: BoxedField.Shape(radius: 8, beside: 11, isCode: false, isFlat: true, isLit: true),
                text: $list.label
            ) { list.add(in: app) }
            let tones = Tones(
                Tones.Tone(text: look.high, fill: look.srf2, edge: look.line),
                hovered: Tones.Tone(text: look.high, fill: look.theme.color.border.strong, edge: look.line)
            )
            SettingButton("Add", tones, beside: 10, above: 5) {
                list.add(in: app)
            } content: {
                if list.isAdding { Loader(size: 12, stroke: 2, color: look.high) } else { Icon(.plus, 13) }
                Line("Add", 12, .medium)
            }
            .disabled(!list.canAdd)
            .opacity(list.canAdd ? 1 : 0.5)
        }
        .levelRow()
        .padding(.top, 2)
    }
}

/// One of them, with how it is signed in below it.
private struct AccountRowView: View {
    let app: AppModel
    let list: AccountList
    let account: ProviderAccount

    @State private var isHovered = false
    @Environment(\.look) private var look

    var body: some View {
        let signIn = list.signIn(of: account)
        VStack(alignment: .leading, spacing: 4) {
            row(isSigning: isRunning(signIn))
            below(signIn)
        }
    }

    private func row(isSigning: Bool) -> some View {
        let isWashed = account.isMain || isHovered
        return HStack(spacing: 11) {
            AccountFace(account: account, isSigning: isSigning)
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 7) {
                    Line(account.label, 13, .medium).foregroundStyle(look.high)
                    if account.isMain { NameTag("Main") }
                }
                if let about = isSigning ? account.aboutSigningIn : account.about {
                    Line(about, 11).foregroundStyle(look.dim)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            actions
        }
        .padding(.vertical, 8)
        .padding(.horizontal, 10)
        .onCard(radius: 10, look.srf.opacity(isWashed ? 1 : 0), line: look.line.opacity(account.isMain ? 1 : 0))
        .moves(Motion.Easing.ease.animation(0.12), with: isWashed)
        .moves(Motion.Easing.ease.animation(0.12), with: account.isMain)
        .hovers($isHovered)
    }

    private var actions: some View {
        let isFree = !list.isBusy(account)
        return HStack(spacing: 4) {
            if list.takesKey(account) {
                BoxedField(
                    name: "API key of \(account.label)",
                    hint: account.isSignedIn ? "Replace key…" : "API key…",
                    shape: BoxedField.Shape(above: 5, beside: 9, size: 12, isCode: false, isFlat: true, isLit: true),
                    isSecret: true,
                    text: typedKey
                )
                .frame(width: 150)
                AccountAction("Save", isEnabled: isFree) {
                    list.saveKey(account, in: app)
                } content: {
                    if isFree { Line("Save", 12, .medium) } else {
                        Loader(size: 12, stroke: 2, color: look.dim).frame(height: 18)
                    }
                }
            }
            if list.canSignIn(account) {
                let says = account.isSignedIn ? "Sign in again" : "Sign in"
                AccountAction(says) {
                    list.startSignIn(account)
                } content: {
                    Icon(.logIn, 13)
                    Line(says, 12, .medium)
                }
            }
            if !account.isMain {
                AccountAction("Set main", isEnabled: isFree) {
                    list.makeMain(account, in: app)
                } content: {
                    Line("Set main", 12, .medium)
                }
            }
            if account.isManaged {
                AccountAction("Remove account", isEnabled: isFree, isDanger: true, hint: "Remove account") {
                    list.remove(account, in: app)
                } content: {
                    Icon(.trash, 13).frame(height: 18)
                }
            }
        }
        .fixedSize()
    }

    private var typedKey: Binding<String> {
        @Bindable var list = list
        return $list[typedFor: account.id]
    }

    @ViewBuilder
    private func below(_ signIn: AgentSignIn?) -> some View {
        let isAbove = account.isSystem && list.login.isSystemAbove
        if !isAbove, list.isAgent {
            Group {
                if list.login.kind == .browser, let signIn, signIn.phase != .cancelled {
                    SignInPanel(signIn: signIn, name: list.name) {
                        list.startSignIn(account)
                    } cancel: {
                        list.cancelSignIn(account)
                    } send: {
                        list.send(code: $0, for: account)
                    }
                } else if list.login.kind == .providerKey, let open = list.keyForm, open.account == account.id {
                    KeyFormView(app: app, form: open.form, name: list.name)
                }
            }
            .padding(EdgeInsets(top: 2, leading: 49, bottom: 8, trailing: 10))
        }
    }
}

/// The letter and the state of an account.
private struct AccountFace: View {
    let account: ProviderAccount
    let isSigning: Bool

    @Environment(\.look) private var look

    var body: some View {
        let card = look.theme.color.surface.card
        Words(account.initial, 12, .semibold)
            .foregroundStyle(look.med)
            .frame(width: 28, height: 28)
            .background(Circle().fill(look.srf2))
            .overlay(alignment: .bottomTrailing) {
                if isSigning {
                    Loader(size: 10, stroke: 2, color: look.med)
                        .background(Circle().fill(card))
                        .offset(x: 2, y: 2)
                } else {
                    Circle()
                        .fill(account.isSignedIn ? providerGreen : look.ghost)
                        .frame(width: 4, height: 4)
                        .padding(2)
                        .background(Circle().fill(card))
                        .offset(x: 1, y: 1)
                }
            }
            // It fades as a whole.
            .compositingGroup()
            .opacity(account.isSignedIn ? 1 : 0.55)
            .accessibilityHidden(true)
    }
}

/// Something to do with an account (`.acct-btn`).
private struct AccountAction<Content: View>: View {
    let name: String
    let isEnabled: Bool
    let isDanger: Bool
    let hint: String?
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(
        _ name: String,
        isEnabled: Bool = true,
        isDanger: Bool = false,
        hint: String? = nil,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.isEnabled = isEnabled
        self.isDanger = isDanger
        self.hint = hint
        self.action = action
        self.content = content()
    }

    var body: some View {
        let fill = isDanger ? rgb(0xf87171, 0.1) : look.srf2
        let tones = Tones(
            Tones.Tone(text: look.dim, fill: fill.opacity(0), edge: .clear),
            hovered: Tones.Tone(text: isDanger ? settingsRed : look.high, fill: fill, edge: .clear)
        )
        SettingButton(name, tones, beside: 10, above: 5, hint: hint, action: action) { content }
            .disabled(!isEnabled)
            .opacity(isEnabled ? 1 : 0.5)
    }
}

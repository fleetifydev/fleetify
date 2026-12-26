import FleetifyCore
import SwiftUI

/// Settings → Account: who is signed in, and where.
struct AccountTab: View {
    let app: AppModel
    let account: AccountModel

    private static let dashboard = "https://app.fleetify.dev/dashboard/settings"

    @Environment(\.look) private var look

    var body: some View {
        // Read again when another account is signed in.
        let _ = app.account
        let details = account.details
        VStack(alignment: .leading, spacing: 0) {
            head(details)
            SettingHeading("Account details")
            card(details)
            SettingButton("Change settings", .ghost(look)) {
                app.core.openLink(url: Self.dashboard)
            } content: {
                Line("Change settings", 12.5, .medium)
                Icon(.externalLink, 12)
            }
            .padding(.bottom, 22)
            SettingHeading("Devices and sign-ins")
            DevicesCard(app: app, account: account)
            SettingHeading("Sign out")
            SettingCard {
                SettingRow("Sign out of Fleetify", "You'll need to sign in again to use Fleet.", isLast: true) {
                    SettingButton("Sign out", .danger) { app.launch?.signOut() } content: {
                        Line("Sign out", 12.5, .medium)
                    }
                }
            }
        }
    }

    private func head(_ details: AccountDetails) -> some View {
        HStack(spacing: 16) {
            Words(details.initials, 19, .semibold, spacing: 0.02)
                .foregroundStyle(look.high)
                .frame(width: 54, height: 54)
                .onCard(radius: 14, look.srf2, line: look.line)
            VStack(alignment: .leading, spacing: 0) {
                Line(details.name, 17, .semibold, spacing: -0.012, leading: 1.25).foregroundStyle(look.high)
                Line(details.email ?? "", 12.5, leading: 1.4).foregroundStyle(look.low).padding(.top, 4)
            }
        }
        .padding(.top, 4)
        .padding(.bottom, 22 + 6)
    }

    private func card(_ details: AccountDetails) -> some View {
        SettingCard {
            SettingRow("Display name", "Shown in chat exports and the sidebar.") {
                SettingValue(details.ownName ?? "—")
            }
            SettingRow("Email", "Managed by your Fleetify identity.") { SettingValue(details.email ?? "") }
            SettingRow("Account ID", "Reference this when contacting support.") { copyID(details) }
            SettingRow("Member since", "When you first joined Fleetify on this device.", isLast: true) {
                SettingValue(account.memberSince)
            }
        }
    }

    private func copyID(_ details: AccountDetails) -> some View {
        let strong = look.theme.color.border.strong
        let tones = Tones(
            Tones.Tone(text: look.low, fill: look.srf, edge: look.line),
            hovered: Tones.Tone(text: look.high, fill: look.srf, edge: strong)
        )
        return SettingButton("Copy ID", tones, radius: 6, beside: 9, above: 5, gap: 6, hint: "Copy ID") {
            if let id = details.id { account.copy(id) }
        } content: {
            Line(details.shortId ?? "—", 11.5, isCode: true)
            if account.isCopied {
                Icon(.check, 11).foregroundStyle(settingsGreen)
            } else {
                Icon(.copy, 11)
            }
        }
    }
}

// MARK: Devices

/// Where the account is signed in (`settings/account/devices-card.tsx`).
private struct DevicesCard: View {
    let app: AppModel
    let account: AccountModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if let devices = account.devices {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(devices.desktops.enumerated()), id: \.element.id) { nth, desktop in
                        if nth > 0 { line }
                        DesktopRow(app: app, account: account, desktop: desktop)
                    }
                    ForEach(Array(devices.browsers.enumerated()), id: \.element.id) { nth, browser in
                        if nth > 0 || !devices.desktops.isEmpty { line }
                        BrowserRow(app: app, account: account, browser: browser)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .onCard(radius: 10, look.srf, line: look.line)
                .padding(.bottom, 10)
                HStack(spacing: 12) {
                    Paragraph(
                        "A Fleetify account is for one person. Don't recognise something? Sign it out.", 11.5
                    )
                    .foregroundStyle(look.dim)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    let row = account.row(.all)
                    if case .asks(let asked) = row.mode {
                        Asks(
                            account: account, which: .all, asked: asked,
                            question: "Sign out everywhere, this device included?", isBusy: row.isBusy
                        )
                    } else {
                        SmallSettingButton("Sign out of all", Tones(Tones.danger.rest)) {
                            account.turn(.all, .asks(.signOut))
                        }
                    }
                }
                .padding(.bottom, account.row(.all).error == nil ? 22 : 8)
                if let error = account.row(.all).error {
                    Wrong(error).frame(maxWidth: .infinity, alignment: .trailing).padding(.bottom, 22)
                }
            } else {
                Line(account.hasFailed ? "Couldn't load your devices." : "Loading your devices…", 12.5)
                    .foregroundStyle(look.low)
                    .padding(.vertical, 12)
                    .padding(.horizontal, 14)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .onCard(radius: 10, look.srf, line: look.line)
                    .padding(.bottom, 10)
            }
        }
        .task(id: app.account) { await account.follow() }
        .onChange(of: app.account) { account.forget() }
    }

    private var line: some View { Rectangle().fill(look.line).frame(height: 1) }
}

/// What a row of the list is in: its icon, its own, and what is done with it.
private struct DeviceRow<Content: View, End: View>: View {
    let icon: Glyph
    @ViewBuilder let content: Content
    @ViewBuilder let end: End

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Icon(icon, 15).foregroundStyle(look.low).padding(.top, 2)
            VStack(alignment: .leading, spacing: 0) { content }
                .frame(maxWidth: .infinity, alignment: .leading)
            end
        }
        .padding(.vertical, 12)
        .padding(.horizontal, 14)
    }
}

private struct DesktopRow: View {
    let app: AppModel
    let account: AccountModel
    let desktop: DeviceDesktop

    @Environment(\.look) private var look

    var body: some View {
        let which = AccountModel.Which.desktop(desktop.id)
        let row = account.row(which)
        DeviceRow(icon: .monitor) {
            if row.mode == .rename {
                RenameField(account: account, desktop: desktop, isBusy: row.isBusy)
            } else {
                name
            }
            About(desktop.about)
            if desktop.isOld {
                About("Update this install to sign it out on its own; \"Sign out of all\" covers it.")
            }
            if !desktop.isSignedOut, !desktop.isOld { sessions(which, isOpen: row.isOpen ?? desktop.isThis) }
            if let error = row.error { Wrong(error) }
        } end: {
            if case .asks(let asked) = row.mode {
                Asks(
                    account: account, which: which, asked: asked,
                    question: asked == .remove ? "Remove?" : "Sign out?", isBusy: row.isBusy
                )
            } else if row.mode == .view, !desktop.actions.isEmpty {
                MenuButton(app: app, which: which)
            }
        }
        .opacity(desktop.isSignedOut ? 0.6 : 1)
    }

    /// Its name, and what there is to know about it at a glance.
    private var name: some View {
        let color = desktop.isOnline ? settingsGreen : look.dim
        return Wrapped(gap: 7) {
            Line(desktop.label, 13, .semibold).foregroundStyle(look.high)
            if desktop.isThis { badge("This device") }
            if desktop.isSignedOut { badge("Signed out") }
            if desktop.isOld { badge("Old version") }
            if !desktop.isSignedOut {
                HStack(spacing: 0) {
                    Group {
                        if desktop.isOnline { Circle().fill(color) } else { Circle().strokeBorder(color, lineWidth: 1) }
                    }
                    .frame(width: 5, height: 5)
                    .padding(.top, 1)
                    .padding(.leading, 1)
                    .padding(.trailing, 3.8)
                    Line(desktop.isOnline ? "Online" : "Offline", 11.5)
                }
                .foregroundStyle(color)
            }
        }
    }

    private func badge(_ text: String) -> some View {
        Line(text, 10.5, .semibold, spacing: 0.04)
            .foregroundStyle(look.low)
            .padding(.vertical, 1)
            .padding(.horizontal, 6)
            .onCard(radius: 5, .clear, line: look.theme.color.border.strong)
            .fixedSize()
    }

    /// The sessions that are open on it, under how many there are.
    @ViewBuilder
    private func sessions(_ which: AccountModel.Which, isOpen: Bool) -> some View {
        let count = desktop.sessions.count
        if count > 0 {
            let says = count == 1 ? "1 open session" : "\(count) open sessions"
            Press(says, radius: 0) { account.unfold(which, !isOpen) } content: { _ in
                HStack(spacing: 4) {
                    Icon(isOpen ? .chevronDown : .chevronRight, 12)
                    Line(says, 11.5)
                }
                .foregroundStyle(look.low)
            }
            .frame(height: 20.13, alignment: .top)
            .padding(.top, 6)
            if isOpen {
                VStack(spacing: 3) {
                    ForEach(Array(desktop.sessions.enumerated()), id: \.offset) { _, session in
                        HStack(spacing: 10) {
                            Line(session.title, 12).foregroundStyle(look.high)
                            Spacer(minLength: 0)
                            Line(session.about, 12).foregroundStyle(look.low).fixedSize()
                        }
                    }
                }
                .padding(.top, 4)
                .padding(.leading, 16)
            }
        } else if desktop.isOnline {
            About("No open sessions shared from this device.")
        }
    }
}

private struct BrowserRow: View {
    let app: AppModel
    let account: AccountModel
    let browser: DeviceBrowser

    @Environment(\.look) private var look

    var body: some View {
        let which = AccountModel.Which.browser(browser.id)
        let row = account.row(which)
        DeviceRow(icon: .globe) {
            RichText(
                content: RichContent(
                    runs: [
                        TextRun(text: "\(browser.label) ", look: TextLook(color: look.high, weight: .semibold)),
                        TextRun(text: "(app.fleetify.dev)", look: TextLook(color: look.low)),
                    ],
                    size: 13
                )
            )
            About(browser.about)
            if let error = row.error { Wrong(error) }
        } end: {
            if case .asks(let asked) = row.mode {
                Asks(account: account, which: which, asked: asked, question: "Sign out?", isBusy: row.isBusy)
            } else {
                MenuButton(app: app, which: which)
            }
        }
    }
}

/// What is said under a row's name.
private struct About: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Paragraph(text, 11.5).foregroundStyle(look.low).padding(.top, 3)
    }
}

private struct Wrong: View {
    let why: String

    init(_ why: String) { self.why = why }

    var body: some View {
        Paragraph(why, 11.5).foregroundStyle(settingsRed).padding(.top, 6)
    }
}

/// Has the user type another name for an install.
private struct RenameField: View {
    let account: AccountModel
    let desktop: DeviceDesktop
    let isBusy: Bool

    /// The most letters a name has.
    private static let most = 64

    @State private var name = ""
    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            BareField(hint: desktop.label, size: 12.5, text: $name)
                .focused($isFocused)
                .onSubmit { save() }
                .onChange(of: name) { if name.count > Self.most { name = String(name.prefix(Self.most)) } }
                .padding(.vertical, 4)
                .padding(.horizontal, 8)
                .onCard(radius: 6, look.srf2, line: look.line)
            SmallSettingButton("Save", .quiet(look)) { save() }.disabled(isBusy)
            SmallSettingButton("Cancel", .quiet(look)) { account.turn(.desktop(desktop.id), .view) }
        }
        .onAppear {
            name = desktop.name ?? ""
            isFocused = true
        }
    }

    private func save() { account.rename(desktop, to: name) }
}

/// Asks whether to go on with what the user picked.
private struct Asks: View {
    let account: AccountModel
    let which: AccountModel.Which
    let asked: AccountModel.Asked
    let question: String
    let isBusy: Bool

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Line(question, 12).foregroundStyle(look.low).fixedSize()
            SmallSettingButton("Confirm", shown: isBusy ? "Working…" : "Confirm", Tones(Tones.danger.rest)) {
                account.agree(which, asked)
            }
            SmallSettingButton("Cancel", .quiet(look)) { account.turn(which, .view) }
        }
        .disabled(isBusy)
    }
}

/// The button that opens a row's menu.
private struct MenuButton: View {
    let app: AppModel
    let which: AccountModel.Which

    @State private var frame = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        SettingButton("Actions", .quiet(look), radius: 6, beside: 6, above: 3) {
            if case .device(which, _) = app.menu { app.closeMenu() } else { app.open(.device(which, by: frame)) }
        } content: {
            Icon(.ellipsis, 14)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { frame = $0 }
    }
}

/// What can be done with one of them.
struct DeviceMenu: View {
    static let width: CGFloat = 190

    let app: AppModel
    let which: AccountModel.Which

    @Environment(\.look) private var look

    /// The page that the menu is of.
    private var account: AccountModel? {
        if case .account(let account) = app.settings?.page { account } else { nil }
    }

    private var desktop: DeviceDesktop? {
        account?.devices?.desktops.first { which == .desktop($0.id) }
    }

    /// How high it is, by which it stays in the window.
    var height: CGFloat {
        let rows = desktop?.actions.count ?? 1
        return CGFloat(rows) * (12.5 * Typography.Body.leading + 14) + 10
    }

    var body: some View {
        VStack(spacing: 0) {
            if let desktop {
                ForEach(desktop.actions, id: \.self) { action in
                    switch action {
                    case .rename: item("Rename") { account?.turn(which, .rename) }
                    case .signOut where desktop.isThis:
                        item("Sign out of this device", isDanger: true) { app.launch?.signOut() }
                    case .signOut: item("Sign this device out", isDanger: true) { account?.turn(which, .asks(.signOut)) }
                    case .remove: item("Remove from list") { account?.turn(which, .asks(.remove)) }
                    }
                }
            } else if case .browser = which {
                item("Sign out", isDanger: true) { account?.turn(which, .asks(.signOut)) }
            }
        }
        .padding(4)
        .frame(width: Self.width - 2)
        .onCard(radius: 8, look.srf2, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.25), y: 8, blur: 24)], radius: 8)
    }

    private func item(_ name: String, isDanger: Bool = false, _ action: @escaping @MainActor () -> Void) -> some View {
        Press(name, radius: 6, ring: .own) {
            app.closeMenu()
            action()
        } content: { isHovered in
            Line(name, 12.5)
                .foregroundStyle(isDanger ? settingsRed : look.high)
                .padding(.vertical, 7)
                .padding(.horizontal, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(box(6).fill(look.ink(isHovered ? 0.06 : 0)))
        }
    }
}

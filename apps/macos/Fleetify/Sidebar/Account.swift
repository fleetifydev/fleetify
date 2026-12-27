import FleetifyCore
import SwiftUI

/// The sidebar's foot (`layout/account-footer.tsx`): who is signed in, and the
/// menu over it.
struct AccountRow<Above: View>: View {
    let model: AppModel
    /// Where the tour finds it.
    var spots: TourSpots?
    /// What is over it, under the line.
    @ViewBuilder let above: Above

    @Environment(\.look) private var look

    var body: some View {
        let account = model.account
        let isOpen = model.menu == .account
        VStack(spacing: 0) {
            Rectangle().fill(look.sidebarLine).frame(height: 1).padding(.bottom, 6)
            above
            Press(account.name, radius: 8) {
                if isOpen { model.closeMenu() } else { model.open(.account) }
            } content: { isHovered in
                let isLit = isHovered || isOpen
                HStack(spacing: 9) {
                    Words(account.initials, 9, .medium, spacing: 0.03)
                        .foregroundStyle(look.ink(0.82))
                        .frame(width: 22, height: 22)
                        .background(Circle().fill(look.ink(0.09)))
                        .overlay(Circle().strokeBorder(look.ink(0.12), lineWidth: 0.5))
                    Words(account.name, 13, .medium, spacing: -0.005)
                        .foregroundStyle(look.high)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Icon(.chevronsUpDown, 13)
                        .foregroundStyle(look.ghost)
                        .frame(width: 18, height: 18)
                }
                .padding(.horizontal, 10)
                .frame(height: 34)
                .background(box(8).fill(look.ink(isLit ? 0.07 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
            }
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: {
                model.accountRow = $0
            }
            .tourSpot(.settings, in: spots)
        }
        .padding(EdgeInsets(top: 6, leading: 6, bottom: 8, trailing: 6))
    }
}

/// The menu of the account's row: the sidebar's glass, a step lighter.
struct AccountMenu: View {
    let model: AppModel

    @Environment(\.look) private var look

    static let docs = "https://fleetify.dev/docs"
    private static let themes: [(mode: ThemeMode, name: String, icon: Glyph)] = [
        (.system, "System", .monitor), (.light, "Light", .sun), (.dark, "Dark", .moon),
    ]

    var body: some View {
        MenuPageView {
            if model.menuPage == .appearance { appearance } else { main }
        }
        .id(model.menuPage)
        .padding(5)
        .background {
            SidebarSurface(radius: 12)
                .overlay(box(12).fill(Color.white.opacity(look.pick(dark: 0.075, light: 0.5))))
        }
        .shadows(look.pick(dark: Self.darkShadows, light: Self.lightShadows), radius: 12)
    }

    private static let darkShadows = [
        TokenShadow(.white.opacity(0.14), spread: 0.5),
        TokenShadow(.white.opacity(0.08), y: 0.5, inset: true),
        TokenShadow(.black.opacity(0.5), y: 14, blur: 36, spread: -8),
    ]
    private static let lightShadows = [
        TokenShadow(.black.opacity(0.12), spread: 0.5),
        TokenShadow(.white.opacity(0.6), y: 0.5, inset: true),
        TokenShadow(.black.opacity(0.22), y: 12, blur: 30, spread: -8),
    ]

    private func run(_ name: String, _ icon: Glyph, ends: [MenuRow.End] = [], _ action: @escaping @MainActor () -> Void)
        -> MenuRow
    {
        MenuRow(name, .icons, icon: icon, ends: ends) {
            model.closeMenu()
            action()
        }
    }

    @ViewBuilder private var main: some View {
        if let email = model.account.email {
            Words(email, 12.5)
                .foregroundStyle(look.dim)
                .frame(height: 12.5 * Typography.Body.leading)
                .padding(EdgeInsets(top: 5, leading: 9, bottom: 4, trailing: 9))
        }
        // The settings have those in their sidebar.
        if model.settings == nil {
            run("Settings", .settings, ends: [.key("⌘,")]) { model.openSettings() }
            run("Help", .circleHelp, ends: [.out]) { model.core.openLink(url: Self.docs) }
            run("Send feedback", .messageCircle) { model.giveFeedback() }
        }
        let theme = Self.themes.first { $0.mode == model.theme } ?? Self.themes[0]
        MenuRow("Appearance", .icons, icon: theme.icon, ends: [.key(theme.name), .more]) {
            model.menuPage = .appearance
        }
        run("Account", .userRound) { model.openSettings(.account) }
        MenuLine(kind: .icons)
        run("Log out", .logOut) { model.notHereYet("Log out") }
    }

    @ViewBuilder private var appearance: some View {
        MenuRow.back("Appearance", .icons) { model.menuPage = .main }
        MenuLine(kind: .icons)
        ForEach(Self.themes, id: \.name) { theme in
            MenuRow(theme.name, .icons, icon: theme.icon, ends: theme.mode == model.theme ? [.tick] : []) {
                model.setTheme(theme.mode)
            }
        }
    }
}

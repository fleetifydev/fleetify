import FleetifyCore
import SwiftUI

/// The settings (`settings-page.tsx`), which take the whole window: their
/// pages' names beside the page that shows.
struct SettingsPage: View {
    let app: AppModel
    let settings: SettingsModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            SettingsSidebar(app: app, settings: settings)
                .frame(width: app.sidebarWidth)
            VStack(spacing: 0) {
                DragArea().frame(height: 44)
                ScrollViewReader { place in
                    ThinScroll {
                        page(place)
                            .padding(.top, 8)
                            .padding(.horizontal, 40)
                            .padding(.bottom, 56)
                            .frame(maxWidth: 760, alignment: .leading)
                            .frame(maxWidth: .infinity)
                    }
                }
                // Each page starts at its top.
                .id(settings.tab)
            }
            .padding(.trailing, 8)
            .background(look.theme.color.surface.card)
        }
    }

    private func page(_ place: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Line(settings.tab.rawValue, 24, .semibold, spacing: -0.022)
                .foregroundStyle(look.high)
                .padding(.bottom, 24)
                .accessibilityAddTraits(.isHeader)
            switch settings.page {
            case .account(let account): AccountTab(app: app, account: account)
            case .general(let general): GeneralTab(app: app, settings: settings, general: general, place: place)
            case .theme: ThemeTab(app: app)
            case .providers(let providers): ProvidersPage(app: app, providers: providers)
            case .plugins: PluginsTab(app: app)
            case .voice(let voice): VoicePage(app: app, voice: voice)
            case .routers(let routers): RoutersPage(routers: routers)
            case .remote(let remote): RemotePage(app: app, remote: remote)
            case .rules(let rules): RulesTab(rules: rules)
            case .diagnostics(let diagnostics): DiagnosticsTab(diagnostics: diagnostics)
            case .notHere:
                Paragraph("This page hasn't moved to the native app so far.", Typography.Body.size)
                    .foregroundStyle(look.dim)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The sidebar of what takes the whole window (`layout/page-sidebar.tsx`): the
/// way back, its name, its parts, and the account.
private struct SettingsSidebar: View {
    let app: AppModel
    let settings: SettingsModel

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 0) {
                    TopButton("Back", hint: "Back (Esc)") { app.closeSettings() } label: {
                        Icon(.chevronLeft, 20, stroke: 1.75)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.leading, topRowLead)
                .frame(height: 44)
                .background(DragArea())
                Line("Settings", 15, .semibold, spacing: -0.01)
                    .foregroundStyle(look.high)
                    .padding(EdgeInsets(top: 6, leading: 16, bottom: 10, trailing: 16))
                ThinScroll {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(SettingsTab.allCases, id: \.self) { tab in
                            PageRow(tab.rawValue, isActive: tab == settings.tab) {
                                app.openSettings(tab)
                            } icon: { _, _ in
                                Icon(tab.icon, 16)
                            }
                        }
                    }
                    .padding(.horizontal, 6)
                }
                AccountRow(model: app) {
                    PageRow("Get Help") { app.core.openLink(url: AccountMenu.docs) } icon: { _, _ in
                        Icon(.circleHelp, 16)
                    }
                    PageRow("Give Feedback") { app.notHereYet("Feedback") } icon: { _, _ in
                        Icon(.messageCircle, 16)
                    }
                }
            }
            .frame(width: app.sidebarWidth - 1)
            Rectangle().fill(look.sidebarLine).frame(width: 1)
        }
        .background(SidebarSurface())
    }
}

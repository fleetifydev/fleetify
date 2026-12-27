import FleetifyCore
import SwiftUI

/// Settings → Providers (`settings/providers-section.tsx`).
struct ProvidersPage: View {
    let app: AppModel
    let providers: ProvidersModel

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            DefaultModelCard(app: app, picking: providers.standard)
            HStack(spacing: 4) {
                tab("Providers", .agents)
                tab("API", .models)
                Spacer(minLength: 0)
            }
            // Under the marks of the tabs, not below them.
            .background(alignment: .bottom) { Rectangle().fill(look.line).frame(height: 1) }
            .padding(.bottom, 18)
            switch providers.shown {
            case .agents(let agents): AgentCardsView(app: app, agents: agents)
            case .models(let models): ProviderCardsView(app: app, providers: models)
            }
        }
        .task { await providers.standard.follow() }
    }

    private func tab(_ name: String, _ tab: ProvidersTab) -> some View {
        let isOn = providers.tab == tab
        return Press(name, radius: 2, ring: .accent) {
            providers.show(tab)
        } content: { isHovered in
            Line(name, 13, isOn ? .semibold : .medium)
                .foregroundStyle(isOn || isHovered ? look.high : look.low)
                .padding(.vertical, 9)
                .padding(.horizontal, 14)
                .padding(.bottom, 2)
                .overlay(alignment: .bottom) {
                    Rectangle().fill(look.high.opacity(isOn ? 1 : 0)).frame(height: 2)
                }
                .moves(Motion.Easing.ease.animation(0.12), with: isOn)
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

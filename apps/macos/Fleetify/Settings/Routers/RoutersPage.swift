import FleetifyCore
import SwiftUI

/// What is said of something that went wrong here.
let routerPink = rgb(0xfca5a5)

/// Settings → Routers (`settings/routers-section.tsx`).
struct RoutersPage: View {
    let routers: RoutersModel

    @Environment(\.look) private var look

    var body: some View {
        Group {
            if let settings = routers.settings {
                VStack(alignment: .leading, spacing: 18) {
                    master(settings)
                    roles(settings.roles)
                    services
                }
            } else {
                Line("Loading routers…", 12.5).foregroundStyle(look.dim).padding(4)
            }
        }
        .task { await routers.follow() }
    }

    private func master(_ settings: RouterSettings) -> some View {
        let name = "Smart routing"
        return SettingCard(below: 0) {
            HStack(spacing: 16) {
                VStack(alignment: .leading, spacing: 3) {
                    Paragraph(name, 13, .medium, leading: 1.3).foregroundStyle(look.high)
                    Paragraph(settings.about, 12).foregroundStyle(look.low)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                SettingSwitch(name: name, isOn: settings.isOn, isBright: true) { routers.turn() }
            }
            .padding(.vertical, 14)
            .padding(.horizontal, 16)
        }
    }

    private func roles(_ roles: [RouterRoleSetting]) -> some View {
        SettingCard(below: 0) {
            VStack(alignment: .leading, spacing: 14) {
                ForEach(roles, id: \.name) { role in
                    if role.name != roles.first?.name { Rectangle().fill(look.line).frame(height: 1) }
                    RoleRow(role: role, picking: routers.picking(of: role.role))
                }
            }
            .padding(.vertical, 14)
            .padding(.horizontal, 16)
        }
    }

    private var services: some View {
        VStack(alignment: .leading, spacing: 8) {
            Line("SERVICES", 11, .bold, spacing: 0.6 / 11)
                .foregroundStyle(look.low)
                .accessibilityAddTraits(.isHeader)
            SettingCard(below: 0) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(routers.cards) { card in
                        if card.id != routers.cards.first?.id { Rectangle().fill(look.line).frame(height: 1) }
                        RouterCardView(card: card)
                    }
                }
                .clipShape(box(9))
            }
        }
    }
}

/// What picks the model, or what carries the calls (`routers/role-switch.tsx`):
/// a click puts one of those that are connected to use.
private struct RoleRow: View {
    let role: RouterRoleSetting
    let picking: RolePicking

    @Environment(\.look) private var look

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            Line(role.name, 12.5, .semibold)
                .foregroundStyle(look.high)
                .padding(.top, 7)
                .frame(width: 64, alignment: .leading)
            VStack(alignment: .leading, spacing: 0) {
                PickRow(
                    name: role.name,
                    shape: RowShape(radius: 9, inner: 6, beside: 11, size: 12.5, spacing: 0),
                    choices: role.choices.map { RowChoice(id: $0.id, name: $0.name, isPicked: $0.isPicked) },
                    isEnabled: !picking.isBusy,
                    pick: picking.pick
                ) { choice in RouterMark(id: choice.id, name: choice.name, size: 15) }
                Paragraph(role.about, 11.5, leading: 1.45).foregroundStyle(look.dim).padding(.top, 6)
                if let error = picking.error {
                    Paragraph(error, 11.5).foregroundStyle(routerPink).padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// The mark of a service (`routers/router-logo.tsx`), in the colour of the text
/// around it where it has none of its own.
struct RouterMark: View {
    let id: String
    let name: String
    let size: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        switch id {
        case "builtin", "notdiamond", "openrouter", "vercel", "requesty", "portkey":
            Logo(tool: "router/\(id)", size: size)
        case "cloudflare": Logo(tool: "cloudflare-workers-ai", size: size)
        case "weave": Logo(tool: "router/weave", size: size).clipShape(box(size * 0.24))
        case "litellm":
            Text(verbatim: "🚅")
                .font(.geist((size * 0.8).rounded()))
                .fixedSize()
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        default:
            // One without a mark: its initial.
            Words(name.prefix(1).uppercased(), (size * 0.5).rounded(), .bold)
                .foregroundStyle(look.low)
                .frame(width: size, height: size)
                .background(box(size * 0.24).fill(look.line))
                .accessibilityHidden(true)
        }
    }
}

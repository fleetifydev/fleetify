import FleetifyCore
import SwiftUI

/// The row under the field of the composer on Fleet's map
/// (`chat/fleet-mode-chip.tsx`): how Fleet works, and what it runs with. With
/// agents to write to there is only what goes with the message.
struct FleetHubRow: View {
    let app: AppModel
    let composer: ComposerModel
    let onMap: ComposerOnMap

    var body: some View {
        HStack(spacing: 6) {
            HStack(spacing: 2) {
                Tool(composer: composer, which: .attach, title: "Attach or start from a source", icon: .plus) {
                    AttachMenu(composer: composer) { app.newSession(from: $0) }
                }
                .small()
                if !onMap.hasTarget {
                    ModeChip(composer: composer, onMap: onMap)
                    ModelChip(composer: composer)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Tool(composer: composer, which: .more, title: "More actions", icon: .ellipsis) {
                MoreMenu(app: app, composer: composer)
            }
            .marked(app.troubles)
            .small()
        }
        .padding(.top, 2)
        .padding(.horizontal, 8)
        .padding(.bottom, 8)
    }
}

extension FleetMode {
    /// `/fleet` colours of the modes (`fleet-mode-meta.ts`). None for the one in
    /// which Fleet does nothing by itself.
    fileprivate var color: Color? {
        switch self {
        case .manual: nil
        case .refineOnly: rgb(0x94a3b8, 0.95)
        case .copilot: rgb(0x60a5fa, 0.95)
        case .auto: rgb(0x40b478, 0.95)
        }
    }
}

private let amber = rgb(0xf59e0b, 0.95)

private struct ModeChip: View {
    let composer: ComposerModel
    let onMap: ComposerOnMap

    @Environment(\.look) private var look

    var body: some View {
        let mode = onMap.mode
        let isOpen = composer.open == .mode
        Press("Fleet mode: \(mode.name)", radius: 5, hint: isOpen ? nil : "Fleet mode") {
            composer.turn(.mode)
        } content: { isHovered in
            HStack(spacing: 5) {
                LogoMark(size: 11).foregroundStyle(look.high)
                Line(mode.name, Typography.Size.s12, .medium)
                if onMap.access == .full {
                    Icon(.shieldAlert, 10, stroke: 2.2)
                        .foregroundStyle(amber)
                        .help("Fleet's agents start with full access")
                }
                Icon(.chevronDown, 9, stroke: 2)
                    .foregroundStyle(look.low)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
            }
            .foregroundStyle(mode.mode.color ?? look.med)
            .padding(.horizontal, 7)
            .padding(.vertical, 2)
            .background(box(5).fill(isOpen ? look.srf2 : look.srf.opacity(isHovered ? 1 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isHovered)
        }
        .fixedSize()
        .opens(.mode, in: composer)
    }
}

/// The menu of Fleet's modes, and of how the agents run that it starts.
struct FleetModeMenu: View {
    let composer: ComposerModel
    let onMap: ComposerOnMap

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            heading("Fleet mode") { LogoMark(size: 10) }
            ForEach(onMap.modes, id: \.mode) { mode in
                row(mode.name, mode.about, mode.mode.color ?? look.dim, isOn: mode.isOn) {
                    composer.pick { composer.act { $0.setFleetMode(mode: mode.mode) } }
                }
            }
            look.line
                .frame(height: 1)
                .padding(.vertical, 4)
                .padding(.horizontal, 6)
            heading("Agents Fleet starts") {}
            row(
                "Ask first", "each agent asks before it edits or runs a command", rgb(0x60a5fa, 0.95),
                isOn: onMap.access == .ask
            ) {
                composer.pick { composer.act { $0.setFleetAccess(access: .ask) } }
            }
            row(
                "Full access", "agents run without asking; Fleet may task full-access agents", amber,
                isOn: onMap.access == .full
            ) {
                composer.pick { composer.act { $0.setFleetAccess(access: .full) } }
            }
        }
        .padding(3)
        .fixedSize()
        .frame(minWidth: 232, alignment: .leading)
        .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.42), y: -8, blur: 28)], radius: 8)
        .isOpen(in: composer)
        .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
        .padding(.bottom, 6)
    }

    private func heading(_ says: String, @ViewBuilder sign: () -> some View) -> some View {
        HStack(spacing: 6) {
            sign()
            Line(says.uppercased(), Typography.Size.s10, .semibold, spacing: 0.03)
        }
        .foregroundStyle(look.dim)
        .padding(EdgeInsets(top: 4, leading: 8, bottom: 5, trailing: 8))
    }

    private func row(
        _ name: String, _ about: String, _ color: Color, isOn: Bool, action: @escaping @MainActor () -> Void
    ) -> some View {
        Press(name, radius: 5, ring: .soft, action: action) { isHovered in
            HStack(spacing: 9) {
                Circle()
                    .fill(color)
                    .frame(width: 7, height: 7)
                    .shadows(isOn ? [TokenShadow(color, blur: 6)] : [], radius: 3.5)
                VStack(alignment: .leading, spacing: 1) {
                    Line(name, Typography.Size.s12_5, isOn ? .semibold : .medium)
                        .foregroundStyle(isOn ? look.high : look.med)
                    Line(about, Typography.Size.s10_5, leading: 1.2).foregroundStyle(look.dim)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if isOn { Icon(.check, 11, stroke: 2.2).foregroundStyle(look.low) }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background(box(5).fill(look.ink(isOn ? 0.06 : isHovered ? 0.04 : 0)))
        }
    }
}

/// What Fleet runs with. The wheel changes the effort over it.
private struct ModelChip: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        let choices = composer.choices
        let isOpen = composer.open == .run
        let says = choices.routed?.title ?? "Scroll to change the effort"
        let own = choices.groups.first { $0.id == choices.group }?.agent
        Press("Model: \(choices.model)", radius: 7, hint: isOpen ? nil : says) {
            composer.turn(.run)
        } content: { isHovered in
            let isOn = isOpen || isHovered
            HStack(spacing: 6) {
                if let agent = choices.routed?.agent ?? own {
                    Logo(tool: agent, size: 13).opacity(isOn ? 1 : 0.85)
                }
                HStack(spacing: 5) {
                    // Where there is too little room, its name gives way.
                    Line(choices.model, Typography.Size.s12_5, spacing: -0.003)
                    Line(choices.effort, Typography.Size.s12_5, spacing: -0.003)
                        .foregroundStyle(look.dim)
                        .fixedSize()
                }
                Icon(.chevronDown, 11)
                    .foregroundStyle(look.dim)
                    .opacity(0.6)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .moves(Motion.Easing.glide.animation(0.2), with: isOpen)
                    .padding(.leading, -1)
            }
            .foregroundStyle(isOn ? look.high : look.low)
            .padding(.leading, 7)
            .padding(.trailing, 6)
            .frame(height: 26)
            .background(box(7).fill(look.ink(isOn ? 0.07 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isOn)
        }
        .opens(.run, in: composer)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { composer.chipFrame = $0 }
        .onDisappear { composer.chipFrame = .zero }
    }
}

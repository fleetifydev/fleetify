import FleetifyCore
import SwiftUI

/// How the next message runs (`chat/run-panel.tsx`): the model by provider, and
/// under it the permissions, the effort and the usage.
struct RunPanel: View {
    static let width: CGFloat = 300

    let composer: ComposerModel
    /// How far from the unit's left edge it is.
    var left: CGFloat = 3

    @Environment(\.look) private var look

    private var choices: ComposerChoices { composer.choices }

    var body: some View {
        let group = choices.groups.first { $0.id == composer.group } ?? choices.groups.first
        VStack(alignment: .leading, spacing: 0) {
            ScrollView(.horizontal) {
                HStack(spacing: 2) {
                    ForEach(choices.groups, id: \.id) { of in
                        Provider(composer: composer, group: of, isOn: of.id == group?.id)
                    }
                }
                .padding(.top, 6)
                .padding(.horizontal, 6)
                .padding(.bottom, 4)
            }
            .scrollIndicators(.never)
            .fixedSize(horizontal: false, vertical: true)
            if let group, group.picksItself == nil {
                AtMost(height: 220) {
                    VStack(spacing: 0) {
                        ForEach(group.models, id: \.id) { ModelRow(composer: composer, group: group.id, model: $0) }
                    }
                    .padding(.horizontal, 6)
                    .padding(.bottom, 6)
                    .comesIn(Motion.Easing.ease.animation(0.2), from: CGSize(width: 0, height: 3))
                }
                // Another provider's models start at their top.
                .id(group.id)
            } else {
                Paragraph(group?.picksItself ?? "Picks the best model for each message.", Typography.Size.s12)
                    .foregroundStyle(look.dim)
                    .padding(.top, 8)
                    .padding(.horizontal, 14)
                    .padding(.bottom, 12)
            }
            VStack(spacing: 0) {
                if !composer.isOnMap, let mode = choices.mode { permissions(mode) }
                if !choices.efforts.isEmpty { effort }
                if composer.state.contextPercent > 0 { Usage(composer: composer) }
            }
            .frame(maxWidth: .infinity)
            .padding(.top, 5)
            .padding(.horizontal, 6)
            .padding(.bottom, 6)
            .overlay(alignment: .top) { Rectangle().fill(look.ink(0.07)).frame(height: 1) }
        }
        .composerFloat(width: Self.width)
        .isOpen(in: composer)
        .comesIn(Motion.Easing.glide.animation(0.26), from: CGSize(width: 0, height: 6))
        .padding(.leading, left)
        .padding(.bottom, 8)
    }

    private func permissions(_ mode: ModeChoice) -> some View {
        RunRowView(composer: composer, row: .permissions, name: "Permissions", value: mode.word) {
            Icon(icon(mode.tone), 14, stroke: 1.9).foregroundStyle(mode.tone == .red ? rgb(0xec6868) : look.dim)
        } content: {
            Segments(options: choices.modes.map(segment)) { option in
                if option.isLocked {
                    composer.pick { composer.leadsToBypass() }
                } else {
                    composer.act { $0.setMode(mode: option.id) }
                }
            }
            .padding(.horizontal, -2)
            Line("Shift+Tab switches from the message box", Typography.Size.s11)
                .foregroundStyle(look.dim)
                .padding(.top, 6)
        }
    }

    private func segment(_ mode: ModeChoice) -> Segment {
        let off = "\(mode.label): turned off. Allow it in Settings → General → Permissions."
        return Segment(
            id: mode.id, name: mode.short, hint: mode.isLocked ? off : mode.label, isPicked: mode.isOn,
            isLocked: mode.isLocked, isRed: mode.tone == .red
        )
    }

    private func icon(_ tone: ModeTone) -> Glyph {
        switch tone {
        case .red: .shieldAlert
        case .violet: .pencilLine
        case .teal: .listChecks
        case .amber: .zap
        case .neutral: .shieldCheck
        }
    }

    private var effort: some View {
        RunRowView(composer: composer, row: .effort, name: "Effort", value: choices.effort) {
            Icon(.gauge, 14, stroke: 1.9).foregroundStyle(look.dim)
        } content: {
            let levels = choices.efforts.map { Segment(id: $0.id, name: $0.label, isPicked: $0.isOn) }
            Segments(options: levels) { level in
                composer.act { $0.setEffort(level: level.id) }
            }
            .padding(.horizontal, -2)
        }
    }
}

extension AnyTransition {
    /// It comes in by itself, and goes down a little.
    @MainActor static var runPanel: AnyTransition {
        .asymmetric(
            insertion: .identity,
            removal: .modifier(active: Leaves(isGone: true), identity: Leaves(isGone: false))
        )
    }
}

private struct Leaves: ViewModifier {
    let isGone: Bool

    func body(content: Content) -> some View {
        content
            .offset(y: isGone ? 4 : 0)
            .opacity(isGone ? 0 : 1)
            .allowsHitTesting(!isGone)
    }
}

/// A provider, whose models show below while the pointer is on it.
private struct Provider: View {
    let composer: ComposerModel
    let group: ModelGroup
    let isOn: Bool

    @Environment(\.look) private var look

    var body: some View {
        Press(group.label, radius: 7, hint: group.lock) {
            if group.picksItself != nil {
                composer.act { $0.setModel(group: group.id, model: group.id) }
            } else {
                composer.group = group.id
            }
        } content: { isHovered in
            HStack(spacing: 6) {
                Logo(tool: group.agent, size: 13)
                Line(group.label, Typography.Size.s12)
            }
            .foregroundStyle(isOn || isHovered ? look.high : look.low)
            .padding(.horizontal, 9)
            .frame(height: 26)
            .background(box(7).fill(look.ink(isOn ? 0.08 : 0)))
            .moves(Motion.Easing.ease.animation(0.15), with: isOn || isHovered)
        }
        .fixedSize()
        .disabled(group.lock != nil)
        .opacity(group.lock == nil ? 1 : 0.4)
        .onHover { if $0, group.lock == nil { composer.group = group.id } }
    }
}

private struct ModelRow: View {
    let composer: ComposerModel
    let group: String
    let model: ModelChoice

    @Environment(\.look) private var look

    var body: some View {
        Press(model.label, radius: 7, hint: model.lock) {
            composer.act { $0.setModel(group: group, model: model.id) }
        } content: { isHovered in
            HStack(spacing: 8) {
                Line(model.label, Typography.Size.s12_5, model.isOn ? .medium : .regular)
                    .foregroundStyle(model.isOn || isHovered ? look.high : look.med)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let window = model.window {
                    Line(window, Typography.Size.s11).monospacedDigit().foregroundStyle(look.dim).fixedSize()
                }
                ZStack {
                    if model.isOn { Icon(.check, 13, stroke: 2.2).foregroundStyle(look.high) }
                }
                .frame(width: 14)
            }
            .padding(.horizontal, 8)
            .frame(minHeight: 30)
            .background(box(7).fill(look.ink(isHovered ? 0.06 : 0)))
            .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
        .disabled(model.lock != nil)
        .opacity(model.lock == nil ? 1 : 0.45)
        .accessibilityAddTraits(model.isOn ? .isSelected : [])
    }
}

/// A row that opens in place, one at a time.
private struct RunRowView<Mark: View, Content: View>: View {
    let composer: ComposerModel
    let row: ComposerModel.RunRow
    let name: String
    let value: String
    @ViewBuilder let mark: Mark
    @ViewBuilder let content: () -> Content

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = composer.row == row
        VStack(spacing: 0) {
            Press(name, radius: 7) {
                composer.row = isOpen ? nil : row
            } content: { isHovered in
                HStack(spacing: 9) {
                    mark
                    Line(name, Typography.Size.s12_5).foregroundStyle(look.med)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Line(value, Typography.Size.s12_5).monospacedDigit().foregroundStyle(look.high).fixedSize()
                    Icon(.chevronRight, 13)
                        .foregroundStyle(look.dim)
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                        .moves(Motion.Easing.glide.animation(0.28), with: isOpen)
                }
                .padding(.horizontal, 8)
                .frame(height: 32)
                .background(box(7).fill(look.ink(isHovered ? 0.05 : 0)))
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
            }
            Unfold(
                isOpen: isOpen, height: Motion.Easing.glide.animation(0.3), fade: Motion.Easing.ease.animation(0.18)
            ) {
                VStack(alignment: .leading, spacing: 0) { content() }
                    .padding(.top, 2)
                    .padding(.leading, 31)
                    .padding(.trailing, 4)
                    .padding(.bottom, 8)
            }
        }
    }
}

/// How full the chat's context is, and the way to make it shorter.
private struct Usage: View {
    let composer: ComposerModel

    @Environment(\.look) private var look

    var body: some View {
        let state = composer.state
        let percent = state.contextPercent
        RunRowView(composer: composer, row: .usage, name: "Usage", value: "\(percent)%") {
            UsageRing(percent: percent, size: 14)
        } content: {
            HStack(spacing: 8) {
                Line("Usage limits", Typography.Size.s11_5).foregroundStyle(look.dim)
                Spacer(minLength: 0)
                if state.canCompact { compact }
            }
            .frame(minHeight: 20)
            .padding(.top, 4)
            HStack(spacing: 8) {
                Line("Context · this chat", Typography.Size.s12)
                    .foregroundStyle(look.high)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Line(state.context, Typography.Size.s12).monospacedDigit().foregroundStyle(look.dim).fixedSize()
                Line("\(percent)%", Typography.Size.s12, .medium)
                    .monospacedDigit()
                    .foregroundStyle(look.low)
                    .fixedSize()
            }
            .padding(.top, 9)
            GeometryReader { bar in
                box(2)
                    .fill(usageColor(percent) ?? rgb(0x6ea2e4))
                    .frame(width: bar.size.width * CGFloat(min(percent, 100)) / 100)
                    .moves(Motion.Easing.ease.animation(0.35), with: percent)
            }
            .frame(height: 4)
            .background(box(2).fill(look.ink(0.08)))
            .padding(.top, 5)
        }
    }

    private var compact: some View {
        Press("Compact", radius: 5) {
            composer.pick { composer.act { $0.compact() } }
        } content: { isHovered in
            Line("Compact", Typography.Size.s11_5)
                .foregroundStyle(look.high)
                .padding(.horizontal, 4)
                .padding(.vertical, 2)
                .background(box(5).fill(look.ink(isHovered ? 0.07 : 0)))
        }
        .padding(.vertical, -2)
        .padding(.horizontal, -4)
    }
}

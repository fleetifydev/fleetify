import FleetifyCore
import SwiftUI

/// What the agent's commands can reach (`chat/sandbox-control.tsx`), for one that
/// can be told that: a switch, or a button with a menu.
struct SandboxButton: View {
    let composer: ComposerModel
    let sandbox: Sandbox

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = composer.open == .sandbox
        let isSwitch = sandbox.isOn != nil
        Press(sandbox.says, radius: 5, ring: .soft, hint: isOpen ? nil : sandbox.hint) {
            if isSwitch { composer.act { $0.turnSandbox() } } else { composer.turn(.sandbox) }
        } content: { isHovered in
            HStack(spacing: 6) {
                if let isOn = sandbox.isOn {
                    Circle().fill(isOn ? rgb(0x40b478) : look.low).frame(width: 5, height: 5)
                }
                Line(sandbox.says, 12, isSwitch ? .medium : .semibold, spacing: 0.005)
            }
            .foregroundStyle(isHovered && isSwitch ? look.high : look.low)
            .padding(.horizontal, isSwitch ? 8 : 7)
            .modifier(RowWash(isOn: isOpen || isHovered))
        }
        .opens(.sandbox, in: composer)
        .padding(.trailing, 1)
        .fixedSize()
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { composer.sandboxWidth = $0 + 2 }
    }
}

/// The menu of that button, over the composer.
struct SandboxMenu: View {
    let composer: ComposerModel
    let sandbox: Sandbox

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Line("Sandbox", 10.5, .medium)
                .foregroundStyle(look.dim)
                .padding(EdgeInsets(top: 5, leading: 9, bottom: 4, trailing: 9))
            ForEach(sandbox.options, id: \.id) { option in
                Press(option.label, radius: 5) {
                    composer.pick { composer.act { $0.setSandbox(id: option.id) } }
                } content: { isHovered in
                    HStack(spacing: 0) {
                        Line(option.label, 12.5, option.isOn ? .semibold : .medium).foregroundStyle(look.high)
                        Spacer(minLength: 8)
                        if option.isOn { Icon(.check, 10).foregroundStyle(look.dim) }
                    }
                    .padding(.vertical, 5)
                    .padding(.horizontal, 10)
                    .background(box(5).fill(option.isOn || isHovered ? look.srf : .clear))
                }
                .accessibilityAddTraits(option.isOn ? .isSelected : [])
            }
        }
        .modifier(ReachFloat(composer: composer, width: 200))
    }
}

/// The rules for the agent's tools (`chat/tool-matrix-editor.tsx`), for one that
/// takes any.
struct ToolsButton: View {
    let composer: ComposerModel
    let rules: ToolRules

    @Environment(\.look) private var look

    var body: some View {
        let isOpen = composer.open == .tools
        Press("Tools", radius: 5, ring: .soft, hint: isOpen ? nil : "Per-tool permissions") {
            composer.turn(.tools)
        } content: { isHovered in
            Line("Tools", 12, .semibold, spacing: 0.005)
                .foregroundStyle(rules.isAnySet ? rgb(0x60a5fa).opacity(0.95) : look.low)
                .padding(.horizontal, 7)
                .modifier(RowWash(isOn: isOpen || isHovered))
        }
        .opens(.tools, in: composer)
        .overlay(alignment: .topLeading) {
            // Over the button, from its left edge on.
            Color.clear.frame(width: 0, height: 0).overlay(alignment: .bottomLeading) {
                if isOpen { ToolsMenu(composer: composer, rules: rules) }
            }
        }
        .padding(.trailing, 1)
        .fixedSize()
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { composer.toolsWidth = $0 + 2 }
    }
}

private struct ToolsMenu: View {
    let composer: ComposerModel
    let rules: ToolRules

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Line("Per-tool permissions", 10.5, .medium).foregroundStyle(look.dim)
                Spacer(minLength: 8)
                if rules.isAnySet {
                    Press("Reset all", radius: 2) {
                        composer.act { $0.resetToolRules() }
                    } content: { isHovered in
                        Line("Reset all", 10.5)
                            .foregroundStyle(isHovered ? look.high : look.dim)
                            .overlay(alignment: .bottom) {
                                (isHovered ? look.high : look.dim).frame(height: 1)
                            }
                            .padding(.horizontal, 2)
                    }
                }
            }
            .padding(EdgeInsets(top: 5, leading: 9, bottom: 6, trailing: 9))
            .overlay(alignment: .bottom) { look.line.frame(height: 1) }
            .padding(.bottom, 2)
            ForEach(rules.tools, id: \.tool) { row($0) }
            if let note = rules.note {
                Line(note, 10.5)
                    .italic()
                    .foregroundStyle(look.dim)
                    .padding(EdgeInsets(top: 5, leading: 9, bottom: 3, trailing: 9))
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(alignment: .top) { look.line.frame(height: 1) }
                    .padding(.top, 4)
            }
        }
        .modifier(ReachFloat(composer: composer, width: 300))
    }

    private func row(_ rule: ToolRule) -> some View {
        HStack(spacing: 8) {
            Line(rule.tool, 12, .medium, isCode: true)
                .foregroundStyle(look.high)
                .fixedSize()
                .frame(minWidth: 80, alignment: .leading)
            Spacer(minLength: 0)
            HStack(spacing: 2) {
                ForEach(rule.options, id: \.label) { option in
                    Press("\(rule.tool): \(option.label)", radius: 4) {
                        composer.act { $0.setToolRule(tool: rule.tool, decision: option.decision) }
                    } content: { isHovered in
                        Line(option.label, 11, option.isOn ? .semibold : .medium, spacing: 0.01)
                            .foregroundStyle(option.isOn || isHovered ? look.high : look.dim)
                            .padding(.vertical, 2)
                            .padding(.horizontal, 7)
                            .background(box(4).fill(option.isOn ? look.srf : look.ink(isHovered ? 0.08 : 0)))
                    }
                    .accessibilityAddTraits(option.isOn ? .isSelected : [])
                }
            }
            .padding(2)
            .background(box(5).fill(look.ink(0.06)))
            .fixedSize()
        }
        .padding(.vertical, 4)
        .padding(.horizontal, 9)
    }
}

/// What lies behind a button of the row under the pointer.
private struct RowWash: ViewModifier {
    let isOn: Bool

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.vertical, 3)
            .background(box(5).fill(look.ink(isOn ? 0.05 : 0)))
            .moves(Motion.Easing.ease.animation(0.12), with: isOn)
    }
}

/// The surface of either menu.
private struct ReachFloat: ViewModifier {
    let composer: ComposerModel
    let width: CGFloat

    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(4)
            .frame(width: width - 2, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.42), y: -8, blur: 28)], radius: 8)
            .isOpen(in: composer)
            .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
            .padding(.bottom, 6)
    }
}

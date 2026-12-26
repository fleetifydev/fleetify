import FleetifyCore
import SwiftUI

/// The models of all agents and providers, and how hard the picked one thinks
/// (`chat/unified-model-picker.tsx`): three columns beside each other.
struct ModelPicker: View {
    let picking: ModelPicking
    /// How far its shadow falls.
    var down: CGFloat = 14

    static let height: CGFloat = 272
    private static let radius: CGFloat = 12

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 0) {
            groups
            if let group = picking.shown { models(of: group) } else { PickerColumn(width: 222) {} }
            efforts
        }
        .frame(height: Self.height)
        .onCard(radius: Self.radius, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.45), y: down, blur: 36)], radius: Self.radius)
        .fixedSize()
    }

    // MARK: Who has them

    private var groups: some View {
        ThinScroll {
            VStack(alignment: .leading, spacing: 0) {
                PickerTitle("Providers")
                let groups = picking.state.groups
                ForEach(Array(groups.enumerated()), id: \.element.id) { nth, group in
                    if nth > 0, groups[nth - 1].section != group.section {
                        Rectangle().fill(look.line).frame(height: 1).padding(.vertical, 4).padding(.horizontal, 6)
                    }
                    GroupRow(group: group, isShown: group.id == picking.shown?.id, picking: picking)
                }
            }
            .padding(4)
        }
        .frame(width: 195)
        .edgeLine()
    }

    // MARK: The models

    private func models(of group: PickerGroup) -> some View {
        let models = picking.models(of: group)
        return PickerColumn(width: 221) {
            PickerTitle("Models")
            if !group.sources.isEmpty { GroupSources(group: group, picking: picking).zIndex(1) }
            if group.isSearched { SearchModels(picking: picking).id(group.id) }
            ThinScroll {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(models, id: \.id) { model in
                        ChoiceRow(name: model.label, isOn: model.isOn) {
                            picking.pick(model, of: group)
                        } end: {
                            if let window = model.window {
                                Line(window, 10, isCode: true).foregroundStyle(look.ghost).fixedSize()
                            }
                        }
                        .disabled(model.isRetired)
                        .opacity(model.isRetired ? 0.4 : 1)
                        .help(model.isRetired ? "Retired — no longer available" : "")
                    }
                    if group.isSearched, models.isEmpty {
                        Line("No models match “\(trimmed(picking.query))”.", 11.5)
                            .foregroundStyle(look.dim)
                            .padding(.vertical, 8)
                            .padding(.horizontal, 10)
                    }
                    if group.picksItself {
                        Paragraph(
                            """
                            Fleetify routes each message to the best model automatically (Not Diamond). Pick a \
                            provider on the left to choose a model yourself.
                            """, 12
                        )
                        .foregroundStyle(look.low)
                        .padding(.vertical, 10)
                        .padding(.horizontal, 12)
                    }
                }
            }
            // Another's models start at their top.
            .id("\(group.id) \(picking.source(of: group) ?? "")")
        }
        .edgeLine()
    }

    // MARK: How hard it thinks

    private var efforts: some View {
        let efforts = picking.state.efforts
        return PickerColumn(width: 122) {
            PickerTitle("Effort")
            ForEach(efforts, id: \.id) { effort in
                ChoiceRow(name: effort.label, isOn: effort.isOn, isGliding: effort.id == "ultra_code") {
                    picking.pick(effort: effort)
                } end: {
                    EmptyView()
                }
            }
        }
        .opacity(efforts.isEmpty ? 0.4 : 1)
        .help(efforts.isEmpty ? "This model has no reasoning effort control" : "")
    }
}

private struct PickerColumn<Content: View>: View {
    let width: CGFloat
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .padding(4)
            .frame(width: width, height: ModelPicker.height, alignment: .topLeading)
            .contentShape(Rectangle())
    }
}

extension View {
    /// The line at a column's end, which takes a point of room.
    fileprivate func edgeLine() -> some View { modifier(EdgeLine()) }
}

private struct EdgeLine: ViewModifier {
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content
            .padding(.trailing, 1)
            .overlay(alignment: .trailing) { Rectangle().fill(look.line).frame(width: 1) }
    }
}

private struct PickerTitle: View {
    let name: String

    @Environment(\.look) private var look

    init(_ name: String) { self.name = name }

    var body: some View {
        Line(name, 11, .medium)
            .foregroundStyle(look.dim)
            .padding(.top, 5)
            .padding(.horizontal, 9)
            .frame(height: 27, alignment: .top)
            .fixedSize()
            .accessibilityAddTraits(.isHeader)
    }
}

/// An agent or a provider, whose models show while the pointer is on it.
private struct GroupRow: View {
    let group: PickerGroup
    let isShown: Bool
    let picking: ModelPicking

    @Environment(\.look) private var look

    var body: some View {
        Press(group.label, radius: 8) {
            picking.press(group)
        } content: { _ in
            HStack(spacing: 10) {
                Logo(tool: group.agent, size: 14)
                    .frame(width: 26, height: 26)
                    .background(box(7).fill(look.ink(group.isChosen ? 0.09 : 0.05)))
                    .overlay(box(7).strokeBorder(look.ink(0.06), lineWidth: 1))
                VStack(alignment: .leading, spacing: 1) {
                    Line(group.label, 12.5, .medium)
                    Line(group.about, 11).foregroundStyle(group.isChosen ? look.low : look.dim)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if group.isChosen {
                    Icon(.check, 13, stroke: 2.2)
                } else if isShown, !group.picksItself {
                    Icon(.chevronRight, 13).foregroundStyle(look.dim)
                }
            }
            .foregroundStyle(look.high)
            .padding(.horizontal, 8)
            .frame(height: 40)
            .background(box(8).fill(look.ink(isShown ? 0.06 : 0)))
            .moves(Motion.Easing.ease.animation(0.12), with: isShown)
        }
        .onHover { if $0 { picking.show(group.id) } }
        .accessibilityAddTraits(group.isChosen ? .isSelected : [])
    }
}

/// The provider behind the agent whose models show.
private struct GroupSources: View {
    let group: PickerGroup
    let picking: ModelPicking

    @Environment(\.look) private var look

    var body: some View {
        let source = picking.source(of: group)
        let name = group.sources.first { $0.id == source }?.label ?? "Provider"
        let isOpen = picking.isSourceOpen
        Press(name, radius: 6) {
            picking.isSourceOpen.toggle()
        } content: { _ in
            HStack(spacing: 6) {
                Line(name, 11.5, .medium).frame(maxWidth: .infinity, alignment: .leading)
                Icon(.chevronDown, 13)
                    .rotationEffect(.degrees(isOpen ? 180 : 0))
                    .moves(Motion.Easing.ease.animation(0.12), with: isOpen)
                    .opacity(0.6)
            }
            .foregroundStyle(look.high)
            .padding(.vertical, 5)
            .padding(.horizontal, 9)
            .onCard(radius: 6, look.srf, line: look.line)
        }
        .overlay(alignment: .topLeading) {
            if isOpen {
                // Right under the button.
                GeometryReader { button in
                    list(source).frame(width: button.size.width).offset(y: button.size.height + 2)
                }
            }
        }
        .padding(.horizontal, 6)
        .padding(.bottom, 6)
    }

    private func list(_ source: String?) -> some View {
        AtMost(height: 218) {
            VStack(spacing: 0) {
                ForEach(group.sources, id: \.id) { one in
                    let isOn = one.id == source
                    Press(one.label, radius: 0) {
                        picking.show(source: one.id)
                    } content: { isHovered in
                        HStack(spacing: 6) {
                            Line(one.label, 11.5, isOn ? .semibold : .regular)
                                .frame(maxWidth: .infinity, alignment: .leading)
                            if isOn { Icon(.check, 10).foregroundStyle(look.dim) }
                        }
                        .foregroundStyle(isOn ? look.high : look.low)
                        .padding(.vertical, 6)
                        .padding(.horizontal, 9)
                        .background(isOn || isHovered ? look.srf : .clear)
                    }
                    .accessibilityAddTraits(isOn ? .isSelected : [])
                }
            }
        }
        .onCard(radius: 6, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.45), y: 10, blur: 24)], radius: 6)
    }
}

private struct SearchModels: View {
    @Bindable var picking: ModelPicking

    var body: some View {
        BoxedField(
            name: "Search models",
            hint: "Search models…",
            shape: BoxedField.Shape(radius: 6, above: 5, beside: 8, size: 12, isCode: false),
            startsFocused: true,
            text: $picking.query
        )
        .padding(.horizontal, 6)
        .padding(.bottom, 6)
    }
}

/// A row of the models and of the effort.
private struct ChoiceRow<End: View>: View {
    let name: String
    let isOn: Bool
    var isGliding = false
    let action: @MainActor () -> Void
    @ViewBuilder let end: End

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 5, action: action) { isHovered in
            HStack(spacing: 7) {
                Group {
                    if isGliding { GlidingWord(name, isOn ? .medium : .regular) } else {
                        Line(name, 12, isOn ? .medium : .regular)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                end
                if isOn { Icon(.check, 10).foregroundStyle(look.dim) }
            }
            .foregroundStyle(isOn ? look.high : look.low)
            .padding(.vertical, 4)
            .padding(.horizontal, 9)
            .background(box(5).fill(isOn || isHovered ? look.srf : .clear))
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// "Ultracode" in purples that glide along it (`.effort-ultra`).
private struct GlidingWord: View {
    let word: String
    let weight: Font.Weight

    private static let colors = [0x7c3aed, 0xa855f7, 0xc084fc, 0x9333ea, 0x7c3aed].map { rgb($0) }

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    init(_ word: String, _ weight: Font.Weight) {
        self.word = word
        self.weight = weight
    }

    var body: some View {
        if reduceMotion { colored(gone: 0) } else {
            TimelineView(.periodic(from: .now, by: 1 / 30)) { time in
                // There in 1.3 seconds, and back in as long.
                let way = (time.date.timeIntervalSinceReferenceDate / 2.6).truncatingRemainder(dividingBy: 1)
                colored(gone: eased(2 * min(way, 1 - way)))
            }
        }
    }

    /// The colours are twice as long as the word.
    private func colored(gone: Double) -> some View {
        let start = UnitPoint(x: -gone, y: 0.5)
        let end = UnitPoint(x: 2 - gone, y: 0.5)
        return Line(word, 12, weight)
            .foregroundStyle(LinearGradient(colors: Self.colors, startPoint: start, endPoint: end))
            .fixedSize()
    }
}

// MARK: The model that new sessions start with

/// "Sessions Default": the model that is picked before the user picks one.
struct DefaultModelCard: View {
    let app: AppModel
    let picking: ModelPicking

    /// Where the button is, and the card it is in.
    @State private var button = CGRect.zero
    @State private var card = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        SettingCard(below: 0) {
            HStack(spacing: 12) {
                Logo(tool: picking.state.tool, size: 20).foregroundStyle(look.high)
                VStack(alignment: .leading, spacing: 1) {
                    Line("Sessions Default", 13, .semibold).foregroundStyle(look.high)
                    Line("Pre-selected when you start a new session.", 11.5).foregroundStyle(look.dim)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if picking.state.hasAny { picks } else {
                    Line("Enable a tile below to pick a session default.", 12).foregroundStyle(look.low).fixedSize()
                }
            }
            .padding(.vertical, 13)
            .padding(.horizontal, 16)
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { card = $0 }
        .padding(.bottom, 18)
    }

    private var isOpen: Bool { if case .models = app.menu { true } else { false } }

    private var picks: some View {
        HStack(spacing: 6) {
            Press("Session default", radius: 7, ring: .accent) {
                if isOpen { return app.closeMenu() }
                picking.open()
                app.open(.models(by: button, of: card))
            } content: { isHovered in
                let isLit = isHovered || isOpen
                HStack(spacing: 8) {
                    shown.frame(maxWidth: .infinity, alignment: .leading)
                    Icon(.chevronDown, 13)
                        .foregroundStyle(look.low)
                        .rotationEffect(.degrees(isOpen ? 180 : 0))
                        .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
                }
                .padding(.vertical, 7)
                .padding(.horizontal, 10)
                .onCard(radius: 7, look.srf, line: isLit ? look.theme.color.border.strong : look.line)
                .moves(Motion.Easing.ease.animation(0.12), with: isLit)
            }
            .modifier(AsWideAs(least: 210, most: 340))
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { button = $0 }
            if picking.state.model != nil { clears }
        }
        .layoutPriority(1)
    }

    @ViewBuilder private var shown: some View {
        if let model = picking.state.model {
            HStack(spacing: 7) {
                Logo(tool: picking.state.tool, size: 14)
                Line(model, 12.5, .medium)
                if let effort = picking.state.effort {
                    Line("·", 10).foregroundStyle(look.dim)
                    Line(effort, 11).foregroundStyle(look.low).fixedSize()
                }
            }
            .foregroundStyle(look.high)
        } else {
            Line("Pick a default…", 12.5).foregroundStyle(look.low)
        }
    }

    /// The button that forgets what is picked.
    private var clears: some View {
        let name = "Clear session default"
        return Press(name, radius: 7, ring: .accent, hint: name) {
            picking.clear()
            if isOpen { app.closeMenu() }
        } content: { isHovered in
            Icon(.x, 14)
                .foregroundStyle(isHovered ? look.high : look.low)
                .frame(width: 28, height: 28)
                .onCard(radius: 7, look.srf, line: isHovered ? look.theme.color.border.strong : look.line)
                .moves(Motion.Easing.ease.animation(0.12), with: isHovered)
        }
    }
}

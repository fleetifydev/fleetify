import FleetifyCore
import SwiftUI

// What the page of the plugins is made of (`marketplace/`).

/// What is new, and what the user should look at.
let pluginFresh = rgb(0x48c78e)
let pluginCaution = rgb(0xfacc15)
let pluginGreen = rgb(0x4ade80)

/// How a button looks.
struct PluginSkin {
    var tones: Tones
    var radius: CGFloat
    var hasEdge = false
    /// How long it takes to look otherwise.
    var fades = 0.1

    private static func tone(_ text: Color, _ fill: Color = .clear, _ edge: Color = .clear) -> Tones.Tone {
        Tones.Tone(text: text, fill: fill, edge: edge)
    }

    /// Solid, and always the same.
    static func solid(_ radius: CGFloat, _ look: Look) -> Self {
        Self(tones: Tones(tone(look.theme.color.surface.card, look.high)), radius: radius)
    }

    /// Solid, but what is under it shows through while the pointer is on it.
    static func glassy(_ fill: Color, _ text: Color) -> Self {
        let hovered = tone(text.opacity(0.88), fill.opacity(0.88))
        return Self(tones: Tones(tone(text, fill), hovered: hovered), radius: 7, fades: 0.12)
    }

    /// Words that fill in under the pointer, or stay filled while it is on.
    static func quiet(
        _ text: Color, _ look: Look, isOn: Bool = false, hasEdge: Bool = true, radius: CGFloat = 7
    ) -> Self {
        let edge = look.theme.color.border.sidebar
        let rest = tone(text, look.srf.opacity(0), edge)
        let on = tone(look.high, look.srf2, edge)
        let tones = isOn ? Tones(on) : Tones(rest, hovered: tone(look.high, look.srf, edge))
        return Self(tones: tones, radius: radius, hasEdge: hasEdge, fades: 0.08)
    }

    /// An outline in the colour of its words, that stays as it is.
    static func outline(_ text: Color, _ edge: Color, radius: CGFloat) -> Self {
        Self(tones: Tones(tone(text, .clear, edge)), radius: radius, hasEdge: true)
    }
}

/// A button of the page.
struct PluginButton<Content: View>: View {
    let name: String
    let skin: PluginSkin
    var above: CGFloat
    var beside: CGFloat
    var gap: CGFloat = 5
    var hint: String?
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        Press(name, radius: skin.radius, ring: .own, hint: hint, action: action) { isHovered in
            let tone = isHovered ? skin.tones.hovered : skin.tones.rest
            HStack(spacing: gap) { content }
                .foregroundStyle(tone.text)
                .padding(.vertical, above)
                .padding(.horizontal, beside)
                .padding(skin.hasEdge ? 1 : 0)
                .background(box(skin.radius).fill(tone.fill))
                .overlay(box(skin.radius).strokeBorder(skin.hasEdge ? tone.edge : .clear, lineWidth: 1))
                .moves(Motion.Easing.ease.animation(skin.fades), with: tone)
        }
        .fixedSize()
    }
}

/// A small one with a mark and nothing around it.
struct PluginMark: View {
    let title: String
    let icon: Glyph
    let color: Color
    let action: @MainActor () -> Void

    var body: some View {
        Press(title, radius: 5, ring: .own, hint: title, action: action) { _ in
            Icon(icon, 12).foregroundStyle(color).frame(width: 24, height: 24)
        }
    }
}

/// Whether something is in use.
struct PluginSwitch: View {
    let name: String
    let hint: String
    let isOn: Bool
    var isBusy = false
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 9, ring: .own, hint: hint, action: turn) { _ in
            ZStack(alignment: .topLeading) {
                box(9).fill(isOn ? pluginGreen : look.srf2)
                box(9).strokeBorder(look.line, lineWidth: 1)
                Circle()
                    .fill(.white)
                    .frame(width: 14, height: 14)
                    .shadows([TokenShadow(.black.opacity(0.25), y: 1, blur: 2)], radius: 7)
                    .offset(x: isOn ? 14 : 2, y: 2)
            }
            .frame(width: 30, height: 18)
            .moves(Motion.Easing.standard.animation(0.18), with: isOn)
        }
        .disabled(isBusy)
        .opacity(isBusy ? 0.55 : 1)
        .moves(Motion.Easing.ease.animation(0.12), with: isBusy)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(isOn ? "On" : "Off")
    }
}

/// A surface with a list on it.
struct PluginList<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 0) { content }
            .frame(maxWidth: .infinity)
            .onCard(radius: 10, look.theme.color.surface.sidebar, line: look.theme.color.border.sidebar)
    }
}

/// What shows in place of a list with nothing in it, or while one is read.
struct PluginHint: View {
    let text: String
    var more: String?
    var icon: Glyph?
    var isLoading = false

    @Environment(\.look) private var look

    var body: some View {
        VStack(spacing: 6) {
            HStack(spacing: 8) {
                if isLoading { Loader(size: 12, stroke: 2, color: look.low) }
                if let icon { Icon(icon, 14).foregroundStyle(look.ghost) }
                Line(text, 12.5)
            }
            if let more {
                Paragraph(more, 11.5, leading: 1.5)
                    .multilineTextAlignment(.center)
                    .foregroundStyle(look.ghost)
                    .frame(maxWidth: 380)
            }
        }
        .foregroundStyle(look.low)
        .frame(maxWidth: .infinity)
        .padding(.vertical, 60)
        .padding(.horizontal, 20)
    }
}

/// What went wrong, in a box of its own.
struct PluginWrong: View {
    let why: String
    var size: CGFloat = 12
    /// Over what there is to discover it has a little more room.
    var isWide = false

    var body: some View {
        Paragraph(why, size)
            .foregroundStyle(settingsRed)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, isWide ? 9 : 8)
            .padding(.horizontal, 12)
            .onCard(
                radius: isWide ? 8 : 7, settingsRed.opacity(isWide ? 0.08 : 0.1),
                line: settingsRed.opacity(isWide ? 0.4 : 0.35)
            )
    }
}

/// The words over a part, in capitals.
struct PluginCaption: View {
    let text: String

    @Environment(\.look) private var look

    init(_ text: String) { self.text = text }

    var body: some View {
        Line(text.uppercased(), 10, .semibold, spacing: 0.1).foregroundStyle(look.ghost)
    }
}

/// Words that lead to a page on the web.
struct PluginLink<Content: View>: View {
    let name: String
    let to: String
    @ViewBuilder let content: Content

    var body: some View {
        Press(name, radius: 2, ring: .own) { openPage(to) } content: { _ in HStack(spacing: 4) { content } }
            .accessibilityAddTraits(.isLink)
    }
}

/// A box for what the user should look at.
struct PluginCautionBox: ViewModifier {
    let above: CGFloat

    func body(content: Content) -> some View {
        content
            .padding(.vertical, above)
            .padding(.horizontal, 12)
            .onCard(radius: 7, pluginCaution.opacity(0.08), line: pluginCaution.opacity(0.35))
    }
}

/// A field of the page, whose edge can be stronger while it has the keyboard.
struct PluginField: View {
    let name: String
    var hint = ""
    var isCode = false
    var isSecret = false
    var size: CGFloat = 12.5
    var above: CGFloat = 8
    var beside: CGFloat = 12
    var radius: CGFloat = 7
    var isLit = true
    var startsFocused = false
    @Binding var text: String
    /// Is told whether it has the keyboard.
    var focused: @MainActor (Bool) -> Void = { _ in }
    var submit: @MainActor () -> Void = {}

    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look

    var body: some View {
        let prompt = Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5))
        Group {
            if isSecret {
                SecureField("", text: $text, prompt: prompt)
            } else {
                TextField("", text: $text, prompt: prompt)
            }
        }
        .textFieldStyle(.plain)
        .font(isCode ? .code(size) : .geist(size))
        .foregroundStyle(look.high)
        .tint(look.high)
        .focused($isFocused)
        .onSubmit { submit() }
        .accessibilityLabel(name)
        .frame(height: size * Typography.Body.leading)
        .padding(.vertical, above)
        .padding(.horizontal, beside)
        .onCard(radius: radius, look.srf, line: isFocused && isLit ? look.line : look.theme.color.border.sidebar)
        .contentShape(Rectangle())
        .onTapGesture { isFocused = true }
        .onAppear { if startsFocused { isFocused = true } }
        .onChange(of: isFocused) { focused(isFocused) }
    }
}

/// So many beside each other, each row as high as what is highest in it.
struct CardColumns: Layout {
    let count: Int
    let gap: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache _: inout ()) -> CGSize {
        let width = proposal.width ?? 0
        let heights = heights(of: subviews, within: width)
        return CGSize(width: width, height: heights.reduce(0, +) + gap * CGFloat(max(0, heights.count - 1)))
    }

    func placeSubviews(in bounds: CGRect, proposal _: ProposedViewSize, subviews: Subviews, cache _: inout ()) {
        let width = width(within: bounds.width)
        var y = bounds.minY
        for (row, height) in heights(of: subviews, within: bounds.width).enumerated() {
            for (nth, view) in subviews.dropFirst(row * count).prefix(count).enumerated() {
                let place = CGPoint(x: bounds.minX + CGFloat(nth) * (width + gap), y: y)
                view.place(at: place, proposal: ProposedViewSize(width: width, height: height))
            }
            y += height + gap
        }
    }

    private func width(within whole: CGFloat) -> CGFloat {
        max(0, (whole - gap * CGFloat(count - 1)) / CGFloat(count))
    }

    private func heights(of subviews: Subviews, within whole: CGFloat) -> [CGFloat] {
        let size = ProposedViewSize(width: width(within: whole), height: nil)
        return stride(from: 0, to: subviews.count, by: count).map { first in
            subviews.dropFirst(first).prefix(count).map { $0.sizeThatFits(size).height }.max() ?? 0
        }
    }
}

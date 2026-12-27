import SwiftUI

// What the page of the MCP servers and its forms are made of. Their buttons
// change at once.

let toolRed = rgb(0xef4444)

/// Something to press, with a line around it where it has an `edge`.
struct ToolButton<Content: View>: View {
    /// Its colours, and the room around what it holds.
    struct Style {
        var text: Color
        var fill = Color.clear
        var edge: Color?
        var above: CGFloat = 5
        var beside: CGFloat = 12
        var radius: CGFloat = 7

        /// One of a few values, or something to turn on.
        static func choice(isOn: Bool, _ look: Look) -> Style {
            isOn
                ? Style(text: look.theme.color.surface.card, fill: look.high, edge: look.line)
                : Style(text: look.med, fill: look.srf, edge: look.line)
        }

        static func outline(_ look: Look, above: CGFloat = 5, beside: CGFloat = 12) -> Style {
            Style(text: look.med, edge: look.theme.color.border.strong, above: above, beside: beside)
        }
    }

    let name: String
    let style: Style
    var hint: String?
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    init(
        _ name: String,
        _ style: Style,
        hint: String? = nil,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.style = style
        self.hint = hint
        self.action = action
        self.content = content()
    }

    var body: some View {
        Press(name, radius: style.radius, hint: hint, action: action) { _ in
            content
                .foregroundStyle(style.text)
                .padding(.vertical, style.above)
                .padding(.horizontal, style.beside)
                .padding(style.edge == nil ? 0 : 1)
                .background(box(style.radius).fill(style.fill))
                .overlay(box(style.radius).strokeBorder(style.edge ?? .clear, lineWidth: 1))
        }
        .fixedSize()
    }
}

/// One of a few values.
struct ToolChoices<Value: Hashable>: View {
    let name: String
    let options: [(value: Value, name: String)]
    let picked: Value
    let pick: @MainActor (Value) -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 6) {
            ForEach(options, id: \.value) { option in
                let isOn = option.value == picked
                ToolButton(option.name, .choice(isOn: isOn, look)) {
                    pick(option.value)
                } content: {
                    Line(option.name, 12, .medium)
                }
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(name)
    }
}

/// A part of a form under its name.
struct ToolPart<Content: View>: View {
    let name: String
    /// How far apart the letters of its name are.
    let spacing: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, spacing: CGFloat = 0.02, @ViewBuilder content: () -> Content) {
        self.name = name
        self.spacing = spacing
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Line(name, 11.5, .medium, spacing: spacing).foregroundStyle(look.med)
            content
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.bottom, 12)
    }
}

extension BoxedField.Shape {
    /// In the forms of this page.
    static func tool(isCode: Bool = false) -> Self { Self(size: 13, isCode: isCode) }
}

/// A form over the settings, whose title has a cross at its end.
struct ToolSheet<Title: View, Content: View>: View {
    let width: CGFloat
    /// How high the window is.
    let window: CGFloat
    /// The room under its title.
    let below: CGFloat
    let form: any PageForm
    @ViewBuilder let title: Title
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        ZStack {
            Color.black.opacity(0.55)
                .contentShape(Rectangle())
                .onTapGesture { form.close() }
                .accessibilityHidden(true)
            AtMost(height: window * 0.85 - 2) {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(alignment: .top, spacing: 0) {
                        title
                            .foregroundStyle(look.high)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityAddTraits(.isHeader)
                        Press("Close", radius: 2) {
                            form.close()
                        } content: { _ in
                            Icon(.x, 16).foregroundStyle(look.dim)
                        }
                        .padding(.vertical, (15 * Typography.Body.leading - 16) / 2)
                    }
                    .padding(.bottom, below)
                    content
                }
                .padding(20)
            }
            .frame(maxWidth: width - 2)
            .onCard(radius: 12, look.theme.color.surface.card, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.4), y: 20, blur: 60)], radius: 12)
            // A press on the form isn't one on what is around it.
            .contentShape(box(12))
            .onTapGesture {}
            .padding(20)
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
    }
}

/// The buttons at the end of a form. `says` is what the second one does.
struct ToolSheetButtons: View {
    let says: String
    let form: any PageForm
    let agree: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            Spacer(minLength: 0)
            ToolButton("Cancel", .outline(look)) {
                form.close()
            } content: {
                Line("Cancel", 12)
            }
            // As high as the one with a line around it.
            let solid = ToolButton<Line>.Style(
                text: look.theme.color.surface.card, fill: look.high, above: 6, beside: 14
            )
            ToolButton(says, solid, action: agree) { Line(says, 12, .semibold) }
        }
    }
}

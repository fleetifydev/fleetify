import FleetifyCore
import SwiftUI

/// A field in a box of its own.
struct BoxedField: View {
    struct Shape {
        var radius: CGFloat = 7
        var above: CGFloat = 7
        var beside: CGFloat = 10
        var size: CGFloat = 12.5
        var isCode = true
        /// On the card's colour, not on a surface of its own.
        var isFlat = false
        /// On the darker of the two surfaces.
        var isDeep = false
        /// Its edge is stronger while it has the keyboard.
        var isLit = false
    }

    let name: String
    let hint: String
    var shape = Shape()
    /// Dots show for what is typed.
    var isSecret = false
    /// A button in it shows what is typed.
    var hasEye = false
    /// It has the keyboard as soon as it is there.
    var startsFocused = false
    @Binding var text: String
    var submit: @MainActor () -> Void = {}

    private enum Part { case shown, hidden }

    @State private var isShown = false
    @FocusState private var focus: Part?
    @Environment(\.look) private var look

    var body: some View {
        let edge = shape.isLit && focus != nil ? look.theme.color.border.strong : look.line
        field
            .textFieldStyle(.plain)
            .font(shape.isCode ? .code(shape.size) : .geist(shape.size))
            .foregroundStyle(look.high)
            .tint(look.high)
            .onSubmit { submit() }
            .frame(height: shape.size * Typography.Body.leading)
            .accessibilityLabel(name)
            .padding(.vertical, shape.above)
            .padding(.leading, shape.beside)
            .padding(.trailing, hasEye ? 32 : shape.beside)
            .onCard(radius: shape.radius, ground, line: edge)
            // The room around the words is the field's too.
            .contentShape(Rectangle())
            .onTapGesture { focus = part }
            .overlay(alignment: .trailing) {
                if hasEye { eye.padding(.trailing, 6) }
            }
            .onAppear { if startsFocused { focus = part } }
    }

    private var ground: Color {
        if shape.isFlat { return look.theme.color.surface.card }
        return shape.isDeep ? look.srf2 : look.srf
    }

    private var part: Part { isSecret && !isShown ? .hidden : .shown }

    @ViewBuilder private var field: some View {
        // What a browser gives a field that says nothing about its hint.
        let prompt = Text(verbatim: hint).foregroundStyle(shape.isLit ? look.ghost : look.high.opacity(0.5))
        if part == .hidden {
            SecureField("", text: $text, prompt: prompt).focused($focus, equals: .hidden)
        } else {
            TextField("", text: $text, prompt: prompt).focused($focus, equals: .shown)
        }
    }

    private var eye: some View {
        let title = isShown ? "Hide" : "Reveal"
        return Press(title, radius: 5, ring: .accent, hint: title) {
            let hadKeyboard = focus != nil
            isShown.toggle()
            // The field is another one now.
            if hadKeyboard { Task { focus = part } }
        } content: { _ in
            Icon(isShown ? .eyeOff : .eye, 13).foregroundStyle(look.dim).frame(width: 24, height: 24)
        }
    }
}

// MARK: One of several values

/// How the field of `Choices` looks.
struct ChoiceShape: Equatable {
    var above: CGFloat
    var before: CGFloat = 9
    var after: CGFloat
    var radius: CGFloat
    var size: CGFloat
    /// How far the arrow is from the end.
    var arrow: CGFloat
    /// How large that is.
    var mark: CGFloat = 12
    var isCode = false
    /// On the card's colour, not on a surface of its own.
    var isFlat = false
    /// As wide as what it is in, not as the longest value.
    var isWide = false
    /// Its edge is stronger while its list is open.
    var isLit = false
    /// Only its value and a small arrow show, in a tile that is drawn around it.
    var isBare = false
    /// With the arrow that a browser draws, on the sidebar's colour.
    var isPlain = false
}

/// The field of `Choices`: what is picked, and the list it opens under it.
struct ChoiceField: View {
    let app: AppModel
    let choices: Choices
    let shape: ChoiceShape

    @State private var frame = CGRect.zero
    @Environment(\.look) private var look

    var body: some View {
        Press(choices.name, radius: shape.isBare ? 2 : shape.radius, ring: .accent) {
            if isOpen { return app.closeMenu() }
            choices.open()
            app.open(.choices(OpenChoices(of: choices, shape: shape), by: frame))
        } content: { _ in
            if shape.isBare { bare } else { boxed }
        }
        .fixedSize(horizontal: !shape.isWide, vertical: true)
        .accessibilityValue(choices.shown)
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(Shell.space)) } action: { frame = $0 }
    }

    private var boxed: some View {
        VStack(alignment: .leading, spacing: 0) {
            // As wide as the longest of them.
            ForEach(choices.options, id: \.id) { option in
                line(option.name).fixedSize().frame(height: 0).opacity(0).accessibilityHidden(true)
            }
            line(choices.shown)
        }
        .foregroundStyle(look.high)
        .padding(.vertical, shape.above)
        .padding(.leading, shape.before)
        .padding(.trailing, shape.after)
        .frame(maxWidth: shape.isWide ? .infinity : nil, alignment: .leading)
        .onCard(radius: shape.radius, ground, line: edge)
        .overlay(alignment: .trailing) {
            Icon(.chevronDown, shape.mark, stroke: shape.isPlain ? 4 : 2)
                .foregroundStyle(shape.isPlain ? look.high : look.dim)
                .padding(.trailing, shape.arrow + 1)
        }
    }

    private var bare: some View {
        line(choices.shown)
            .foregroundStyle(look.high)
            .padding(.trailing, shape.after)
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .trailing) {
                Path { path in
                    path.move(to: .zero)
                    path.addLine(to: CGPoint(x: 8, y: 0))
                    path.addLine(to: CGPoint(x: 4, y: 4))
                    path.closeSubpath()
                }
                .fill(look.dim)
                .frame(width: 8, height: 4)
                .offset(x: -1, y: 1)
            }
    }

    private var ground: Color {
        if shape.isPlain { return look.theme.color.surface.sidebar }
        return shape.isFlat ? look.theme.color.surface.card : look.srf
    }

    private var edge: Color { shape.isLit && isOpen ? look.theme.color.border.strong : look.line }

    private var isOpen: Bool {
        if case .choices(let open, _) = app.menu { open.choices === choices } else { false }
    }

    private func line(_ text: String) -> some View { Line(text, shape.size, isCode: shape.isCode) }
}

/// The values to pick from, and the field that they opened from.
struct OpenChoices: Equatable {
    let choices: Choices
    let shape: ChoiceShape

    init(of choices: Choices, shape: ChoiceShape) {
        self.choices = choices
        self.shape = shape
    }

    static func == (one: OpenChoices, other: OpenChoices) -> Bool { one.choices === other.choices }
}

/// The list of `Choices`.
struct ChoiceList: View {
    let app: AppModel
    let open: OpenChoices
    /// The field, and the most room there is for the list.
    let field: CGRect
    let room: CGFloat

    /// The most of it that shows.
    static let most: CGFloat = 260

    @State private var hovered: Int?
    @Environment(\.look) private var look

    var body: some View {
        let choices = open.choices
        ScrollViewReader { place in
            AtMost(height: min(Self.most, room) - 2) {
                VStack(spacing: 0) {
                    ForEach(Array(choices.options.enumerated()), id: \.offset) { nth, option in
                        if nth == 0, choices.hasHint { hint(option).id(nth) } else { row(nth, option).id(nth) }
                    }
                }
                .padding(3)
            }
            .onAppear { place.scrollTo(choices.picked) }
            .onChange(of: choices.on) { if let on = choices.on { place.scrollTo(on) } }
        }
        .modifier(AsWideAs(least: field.width - 2, most: 600))
        .onCard(radius: open.shape.radius + 1, look.theme.color.surface.popover, line: look.line)
        .shadows([TokenShadow(.black.opacity(0.45), y: 10, blur: 24)], radius: open.shape.radius + 1)
    }

    private func hint(_ option: Choices.Option) -> some View {
        Line(option.name, open.shape.size)
            .foregroundStyle(look.dim)
            .padding(.vertical, 5)
            .padding(.horizontal, open.shape.before - 4)
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ nth: Int, _ option: Choices.Option) -> some View {
        let isPicked = nth == open.choices.picked
        return Press(option.name, radius: 5) {
            open.choices.pick(nth)
            app.closeMenu()
        } content: { isHovered in
            HStack(spacing: 0) {
                Line(option.name, open.shape.size, isCode: open.shape.isCode)
                    .foregroundStyle(look.high)
                    .fixedSize()
                Spacer(minLength: isPicked ? 10 : 0)
                if isPicked { Icon(.check, 10).foregroundStyle(look.dim) }
            }
            .padding(.vertical, 5)
            .padding(.horizontal, open.shape.before - 4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(box(5).fill(look.ink(isHovered || nth == open.choices.on ? 0.06 : 0)))
        }
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }
}

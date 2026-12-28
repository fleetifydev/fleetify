import FleetifyCore
import SwiftUI

// What the servers' page and their form are made of.

/// A button of the settings (`.s-btn` in `settings-ui.css`).
struct ServerButton: View {
    enum Kind { case plain, outline, primary }

    /// The room around what it holds, and its corners.
    struct Shape {
        var above: CGFloat = 6
        var beside: CGFloat = 12
        var radius: CGFloat = 8
        var gap: CGFloat = 6
        /// It is no narrower than this.
        var least: CGFloat = 0
    }

    let name: String
    let kind: Kind
    let shape: Shape
    let icon: Glyph?
    let iconSize: CGFloat
    /// Its words. It is its icon alone without any.
    let says: String?
    let isBusy: Bool
    /// It can be pressed.
    let isFree: Bool
    let hint: String?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    init(
        _ name: String,
        _ kind: Kind,
        _ shape: Shape = Shape(),
        icon: Glyph? = nil,
        iconSize: CGFloat = 14,
        says: String?,
        isBusy: Bool = false,
        isFree: Bool = true,
        hint: String? = nil,
        action: @escaping @MainActor () -> Void
    ) {
        self.name = name
        self.kind = kind
        self.shape = shape
        self.icon = icon
        self.iconSize = iconSize
        self.says = says
        self.isBusy = isBusy
        self.isFree = isFree
        self.hint = hint
        self.action = action
    }

    var body: some View {
        SettingButton(
            name, tones, radius: shape.radius, beside: shape.beside, above: shape.above, hint: hint, action: action
        ) {
            HStack(spacing: shape.gap) {
                if isBusy {
                    Loader(size: iconSize, stroke: 2, color: tones.rest.text)
                } else if let icon {
                    Icon(icon, iconSize)
                }
                if let says { Line(says, 12, kind == .primary ? .semibold : .medium) }
            }
            .frame(minWidth: max(0, shape.least - 2 * (shape.beside + 1)))
        }
        .disabled(!isFree)
    }

    private var tones: Tones {
        // As in a browser, what can't be pressed fades as a whole.
        let seen = isFree ? 1 : 0.5
        switch kind {
        case .plain:
            return Tones(
                Tones.Tone(text: look.dim.opacity(seen), fill: look.srf2.opacity(0), edge: .clear),
                hovered: Tones.Tone(text: look.high, fill: look.srf2, edge: .clear)
            )
        case .outline:
            guard !isFree else { return .outline(look) }
            return Tones(
                Tones.Tone(text: look.med.opacity(seen), fill: look.srf.opacity(seen), edge: look.line.opacity(seen))
            )
        case .primary:
            // Its words stay as they are, on what is behind the button.
            let card = look.theme.color.surface.card
            return Tones(
                Tones.Tone(text: card, fill: look.high.opacity(seen), edge: .clear),
                hovered: Tones.Tone(text: card, fill: look.med, edge: .clear)
            )
        }
    }
}

/// Something that went wrong, in a box of its own.
struct ErrorBox: View {
    let why: String
    let beside: CGFloat
    /// Of its words, where that isn't the theme's for errors.
    var color: Color?

    @Environment(\.look) private var look

    var body: some View {
        Paragraph(why, 12)
            .foregroundStyle(color ?? look.theme.color.error.text)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 8)
            .padding(.horizontal, beside)
            .background(box(7).fill(rgb(0xef4444, 0.1)))
    }
}

/// The end of what ssh wrote, folded away under what it means
/// (`remote/error-details.tsx`).
struct SshOutput: View {
    let text: String
    let isOpen: Bool
    let turn: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Press("Details", radius: 2, ring: .accent, action: turn) { _ in
                HStack(spacing: 3) {
                    Line("Details", 12, .medium)
                    Icon(.chevronRight, 12)
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                        .moves(Motion.Easing.ease.animation(0.12), with: isOpen)
                }
                .foregroundStyle(look.dim)
            }
            .accessibilityValue(isOpen ? "Open" : "Closed")
            if isOpen {
                AtMost(height: 178) {
                    Text(verbatim: text)
                        .font(.code(11.5))
                        // The system's monospace is 1.2 times its size high.
                        .lineSpacing((Typography.Body.leading - 1.2) * 11.5)
                        .foregroundStyle(look.med)
                        // It is what the user looks up, or sends to somebody.
                        .textSelection(.enabled)
                        .padding(.vertical, 8)
                        .padding(.horizontal, 10)
                }
                .onCard(radius: 7, look.srf, line: look.line)
            }
        }
        .padding(.top, 6)
    }
}

// MARK: Parts of the form

/// A part of the form under its name, with a hint under it.
struct NamedPart<Content: View>: View {
    let name: String
    let hint: String?
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(_ name: String, hint: String? = nil, @ViewBuilder content: () -> Content) {
        self.name = name
        self.hint = hint
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            Line(name, 11.5, .medium).foregroundStyle(look.med)
            content
            if let hint { Paragraph(hint, 11.5, leading: 1.45).foregroundStyle(look.dim) }
        }
        .padding(.bottom, 14)
    }
}

/// How the connection to a server stands. What went wrong takes the lines it
/// needs, the dot beside the first.
struct ServerStanding: View {
    let standing: ProviderStanding

    @Environment(\.look) private var look

    var body: some View {
        if standing.tone == .bad {
            HStack(alignment: .top, spacing: 7) {
                Circle().fill(settingsRed).frame(width: 7, height: 7).padding(.top, 5)
                Paragraph(standing.text, 12, .medium, leading: 17 / 12).foregroundStyle(look.med)
            }
            .accessibilityElement(children: .combine)
        } else {
            StandingPill(standing: standing)
        }
    }
}

/// One of a few values. The arrow keys go from one to the next.
struct OneOf<Value: Equatable>: View {
    let name: String
    let options: [(value: Value, name: String)]
    let picked: Value
    /// It stands in a line with other things, without its name over it.
    var isInline = false
    let pick: @MainActor (Value) -> Void

    @FocusState private var focus: String?
    @Environment(\.look) private var look

    var body: some View {
        if isInline { choice } else { NamedPart(name) { choice } }
    }

    private var choice: some View {
        HStack(spacing: 2) {
            ForEach(options, id: \.name) { option in
                self.option(option.name, isOn: option.value == picked) { pick(option.value) }
                    .focused($focus, equals: option.name)
            }
        }
        .padding(2)
        .onCard(radius: 9, look.srf, line: look.line)
        .fixedSize()
        .onMoveCommand { way in
            switch way {
            case .left, .up: move(options.count - 1)
            case .right, .down: move(1)
            default: break
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(name)
    }

    private func move(_ step: Int) {
        let at = options.firstIndex { $0.value == picked } ?? 0
        let next = options[(at + step) % options.count]
        pick(next.value)
        focus = next.name
    }

    private func option(_ name: String, isOn: Bool, pick: @escaping @MainActor () -> Void) -> some View {
        let shadow = TokenShadow(.black.opacity(isOn ? 0.18 : 0), y: 1, blur: 2)
        return Press(name, radius: 7, ring: .own, action: pick) { _ in
            Line(name, isInline ? 11.5 : 12, isOn ? .semibold : .medium)
                .foregroundStyle(isOn ? look.high : look.dim)
                .padding(.vertical, isInline ? 4 : 5)
                .padding(.horizontal, isInline ? 10 : 12)
                .background(box(7).fill(look.theme.color.surface.card.opacity(isOn ? 1 : 0)))
                .shadows([shadow], radius: 7)
                .moves(Motion.Easing.ease.animation(0.12), with: isOn)
        }
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

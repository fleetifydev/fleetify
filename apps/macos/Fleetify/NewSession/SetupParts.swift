import SwiftUI

enum SetupText {
    /// How large the words of the row are, and most of its menus'.
    static let size: CGFloat = 11.5
    /// What is free between a chip and its menu.
    static let apart: CGFloat = 6

    /// How high a list in a menu can be that is `highest` itself, with `most` for
    /// the list and `rest` for what is over it: one of the two scrolls, not both.
    static func list(most: CGFloat, in highest: CGFloat, rest: CGFloat) -> CGFloat {
        min(most, max(80, highest - rest))
    }
}

/// A chip of the row (`Chip` in `chat/session-toolbar.tsx`), with its parts
/// beside each other.
struct Chip<Content: View>: View {
    let name: String
    let hint: String?
    let isOpen: Bool
    let isEnabled: Bool
    /// It opens a menu, which its arrow says.
    let hasArrow: Bool
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    init(
        _ name: String,
        hint: String? = nil,
        isOpen: Bool = false,
        isEnabled: Bool = true,
        hasArrow: Bool = false,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.name = name
        self.hint = hint
        self.isOpen = isOpen
        self.isEnabled = isEnabled
        self.hasArrow = hasArrow
        self.action = action
        self.content = content()
    }

    var body: some View {
        Press(name, radius: 6, hint: hint, action: action) { isHovered in
            let wash = isOpen ? 0.1 : isHovered ? 0.06 : 0
            HStack(spacing: 5) {
                content
                if hasArrow {
                    Icon(.chevronDown, 10)
                        .foregroundStyle(look.dim)
                        .rotationEffect(.degrees(isOpen ? 180 : 0))
                        .moves(Motion.Easing.ease.animation(0.15), with: isOpen)
                        .padding(.leading, -1)
                }
            }
            .foregroundStyle(look.high)
            .padding(.horizontal, 9)
            .frame(height: 24)
            .background(box(6).fill(look.ink(wash)).moves(Motion.Easing.ease.animation(0.12), with: wash))
        }
        .disabled(!isEnabled)
        .opacity(isEnabled ? 1 : 0.5)
    }
}

extension View {
    /// Has a menu of the row stand over this chip while it is open. `content` is
    /// told how high the menu can be.
    func setupMenu(
        _ which: ComposerModel.Open, width: CGFloat, in composer: ComposerModel, window: CGFloat,
        @ViewBuilder _ content: @escaping (CGFloat) -> some View
    ) -> some View {
        let isOpen = composer.open == which
        return opens(which, in: composer)
            .overlay {
                if isOpen {
                    GeometryReader { chip in
                        // The row may be in the middle of the page: the menu ends
                        // below the window's top row.
                        let free = chip.frame(in: .named(Shell.space)).minY - SetupText.apart - 44
                        let highest = max(0, min(420, window * 0.6, free))
                        SetupMenu(width: width, highest: highest) { content(highest) }
                            .isOpen(in: composer)
                            .frame(width: chip.size.width, height: chip.size.height, alignment: .bottomLeading)
                            .offset(y: -chip.size.height - SetupText.apart)
                    }
                }
            }
    }
}

private struct SetupMenu<Content: View>: View {
    let width: CGFloat
    let highest: CGFloat
    @ViewBuilder let content: Content

    @Environment(\.look) private var look

    var body: some View {
        AtMost(height: highest - 2) { content }
            .frame(width: width - 2)
            .fixedSize(horizontal: false, vertical: true)
            .onCard(radius: 8, look.theme.color.surface.popover, line: look.line)
            .shadows([TokenShadow(.black.opacity(0.35), y: -14, blur: 36)], radius: 8)
            .comesIn(Motion.Easing.easeOut.animation(0.14), from: CGSize(width: 0, height: 4))
    }
}

/// A row of a menu, which the pointer fills with `fill`.
struct SetupItem<Content: View>: View {
    let name: String
    let radius: CGFloat
    let fill: Color
    /// What it is filled with without the pointer.
    var rest = Color.clear
    var hint: String?
    let action: @MainActor () -> Void
    @ViewBuilder let content: Content

    var body: some View {
        Press(name, radius: radius, hint: hint, action: action) { isHovered in
            content
                .frame(maxWidth: .infinity, alignment: .leading)
                .background {
                    ZStack {
                        box(radius).fill(rest)
                        box(radius).fill(fill).opacity(isHovered ? 1 : 0)
                    }
                    .moves(Motion.Easing.ease.animation(0.1), with: isHovered)
                }
        }
    }
}

/// A heading, in capitals. `spacing` is in points.
struct SetupHeading: View {
    let text: String
    let size: CGFloat
    let weight: Font.Weight
    let spacing: CGFloat

    @Environment(\.look) private var look

    var body: some View {
        Line(text.uppercased(), size, weight, spacing: spacing / size).foregroundStyle(look.dim)
    }
}

/// A field with no box of its own.
struct BareField: View {
    let hint: String
    let size: CGFloat
    var isCode = false
    @Binding var text: String

    @Environment(\.look) private var look

    var body: some View {
        // What a browser gives a field that says nothing about its hint.
        TextField("", text: $text, prompt: Text(verbatim: hint).foregroundStyle(look.high.opacity(0.5)))
            .textFieldStyle(.plain)
            .font(isCode ? .code(size) : .geist(size))
            .foregroundStyle(look.high)
            .tint(look.high)
            .frame(height: size * Typography.Body.leading)
            .accessibilityLabel(hint)
    }
}

/// Why something didn't work, in the monospace.
struct Refusal: View {
    let why: String
    let size: CGFloat

    /// The height of that font's own lines.
    private static let natural: CGFloat = 1.19

    var body: some View {
        let more = (Typography.Body.leading - Self.natural) * size
        Text(verbatim: why)
            .font(.code(size))
            .lineSpacing(more)
            .padding(.vertical, more / 2)
            .fixedSize(horizontal: false, vertical: true)
            .foregroundStyle(rgb(0xef4444))
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The line under a part of a menu.
struct SetupLine: View {
    @Environment(\.look) private var look

    var body: some View { Rectangle().fill(look.line).frame(height: 1) }
}

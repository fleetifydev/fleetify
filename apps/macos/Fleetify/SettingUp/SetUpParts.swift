import FleetifyCore
import SwiftUI

/// The parts that the widgets of the set-up share.
enum SetUpLook {
    /// How wide the chat is at most, and the room beside what is in it.
    static let width: CGFloat = 640
    static let beside: CGFloat = 28

    static let red = rgb(0xf87171)
    static let good = rgb(0x43c97f)
    static let amber = rgb(0xf59e0b)

    static let quick = Motion.Easing.ease.animation(0.12)
}

/// The colours of a solid button: one to press, or one that can't be yet.
struct SetUpTones {
    let fill: Color
    let text: Color

    static func lit(_ look: Look) -> Self {
        Self(fill: look.theme.color.button.onboarding, text: look.theme.color.button.onOnboarding)
    }

    static func unlit(_ look: Look) -> Self {
        Self(fill: look.theme.color.surface.secondary, text: look.theme.color.text.pageTertiary)
    }
}

/// A solid button.
struct SetUpButton: View {
    struct Shape {
        var height: CGFloat = 22
        var beside: CGFloat = 9
        var radius: CGFloat = 5
        var gap: CGFloat = 4
        var size: CGFloat = 11
    }

    let name: String
    var shape = Shape()
    /// It has other colours than the usual ones.
    var tones: SetUpTones?
    /// How large the arrow after its words is, if it has one.
    var arrow: CGFloat?
    /// It says something else than its name.
    var says: String?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let tones = tones ?? (isEnabled ? .lit(look) : .unlit(look))
        Press(name, radius: shape.radius, ring: .own, action: action) { isHovered in
            HStack(spacing: shape.gap) {
                Line(says ?? name, shape.size, .semibold)
                if let arrow { Icon(.arrowRight, arrow, stroke: 2.4) }
            }
            .foregroundStyle(tones.text)
            .fixedSize()
            .padding(.horizontal, shape.beside)
            .frame(height: shape.height)
            .background(box(shape.radius).fill(tones.fill.opacity(isHovered && arrow == nil ? 0.88 : 1)))
            .moves(SetUpLook.quick, with: isHovered)
        }
        .fixedSize()
    }
}

/// A button with only an edge.
struct SetUpQuiet: View {
    let name: String
    var height: CGFloat = 24
    var beside: CGFloat = 9
    var size: CGFloat = 11
    var edge = 0.12
    var icon: Glyph?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(name, radius: 5, ring: .own, action: action) { _ in
            HStack(spacing: 5) {
                Line(name, size, .medium)
                if let icon { Icon(icon, 10) }
            }
            .foregroundStyle(look.theme.color.text.pageSecondary)
            .padding(.horizontal, beside)
            .frame(height: height)
            .overlay(box(5).strokeBorder(.white.opacity(edge), lineWidth: 1))
        }
        .fixedSize()
    }
}

/// Words to press, with a line under them.
struct SetUpWordsPress: View {
    let says: String
    var size: CGFloat = 11
    var icon: Glyph?
    let action: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        let color = look.theme.color.text.pageSecondary
        Press(says, radius: 2, ring: .own, action: action) { _ in
            HStack(spacing: 5) {
                Line(says, size, .medium)
                    .overlay(alignment: .bottom) { Rectangle().fill(color).frame(height: 1).padding(.bottom, 2) }
                if let icon { Icon(icon, 10) }
            }
            .foregroundStyle(color)
        }
        .fixedSize()
    }
}

/// What a widget is on.
struct SetUpPanel<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .onCard(radius: 10, .white.opacity(0.02), line: .white.opacity(0.08))
            .shadows(
                [
                    TokenShadow(.white.opacity(0.025), y: 1, inset: true),
                    TokenShadow(.black.opacity(0.28), y: 6, blur: 20),
                ],
                radius: 10
            )
            .padding(.top, 12)
    }
}

/// The darker end of a panel.
struct SetUpFoot<Content: View>: View {
    var above: CGFloat = 7
    var gap: CGFloat = 10
    @ViewBuilder let content: Content

    var body: some View {
        HStack(spacing: gap) { content }
            .padding(.vertical, above)
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity)
            .background(.black.opacity(0.18))
            .overlay(alignment: .top) { Rectangle().fill(.white.opacity(0.05)).frame(height: 1) }
    }
}

/// How one stands: a mark, and words but for a check, which says it all.
struct SetUpPill: View {
    let mark: SetUpMark
    let says: String

    @Environment(\.look) private var look

    var body: some View {
        let text = look.theme.color.text
        HStack(spacing: 6) {
            switch mark {
            case .pending: Circle().fill(text.pageTertiary).frame(width: 5, height: 5)
            case .running: Loader(size: 10, stroke: 2, color: text.pageTertiary)
            case .good: Icon(.check, 15, stroke: 2.5).foregroundStyle(SetUpLook.good)
            case .open: Circle().fill(SetUpLook.amber.opacity(0.92)).frame(width: 6, height: 6)
            case .bad: Icon(.x, 10, stroke: 2.8).foregroundStyle(SetUpLook.red.opacity(0.92))
            }
            if mark != .good { Line(says, 11, .medium) }
        }
        .foregroundStyle(mark == .pending || mark == .running ? text.pageTertiary : text.pageSecondary)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(says)
    }
}

/// The text of the set-up, line by line.
struct SetUpText: View {
    static let size: CGFloat = 13
    static let leading: CGFloat = 1.55

    let lines: [SetUpLine]

    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                RichText(content: RichContent(runs: line.words.map(run), size: Self.size, leading: Self.leading))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private func run(_ words: SetUpWords) -> TextRun {
        TextRun(
            text: words.text,
            look: TextLook(
                color: look.high, weight: words.isStrong ? .bold : .regular, isCode: words.isCode,
                isItalic: words.isSlanted
            )
        )
    }
}

/// A question about the user's privacy: two equal buttons, neither of them picked
/// for the user (`consent-widget.tsx`).
struct ConsentButtons: View {
    let choices: [SetUpChoice]
    var isAnswered = false
    let answer: @MainActor (Bool) -> Void

    @Environment(\.look) private var look

    var body: some View {
        HStack(spacing: 8) {
            ForEach(choices, id: \.says) { choice in
                Press(choice.says, radius: 8, ring: .own) {
                    answer(choice.isOn)
                } content: { _ in
                    Line(choice.says, 13, .medium)
                        .foregroundStyle(look.high)
                        .padding(.vertical, 9)
                        .padding(.horizontal, 16)
                        .onCard(radius: 8, look.theme.color.surface.secondary, line: .white.opacity(0.08))
                }
                .fixedSize()
            }
        }
        .disabled(isAnswered)
        .opacity(isAnswered ? 0.6 : 1)
        .moves(Motion.Easing.ease.animation(0.2), with: isAnswered)
        .padding(.top, 10)
    }
}

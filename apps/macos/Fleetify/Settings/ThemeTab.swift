import FleetifyCore
import SwiftUI

/// Settings → Theme (`theme/theme-mode-cards.tsx`, `chat/chat-style-picker.tsx`).
struct ThemeTab: View {
    let app: AppModel

    /// How wide an intro gets here.
    private static let intro: CGFloat = 540

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SettingHeading("Appearance")
            SettingIntro(
                .plain("Choose how Fleetify looks. "), .strong("System"),
                .plain(" follows your operating system's appearance and updates automatically.")
            )
            .frame(maxWidth: Self.intro, alignment: .leading)
            ModeCards(app: app).padding(.bottom, 36)
            SettingHeading("Chat style")
            SettingIntro(
                .plain("Choose how conversations read. You can also switch from the "), .strong("⋯"),
                .plain(" menu in the chat.")
            )
            .frame(maxWidth: Self.intro, alignment: .leading)
            HStack(alignment: .top, spacing: 12) {
                ForEach(ChatStyle.allCases, id: \.self) { style in
                    // Only one of them is in this app so far.
                    StyleCard(style: style, isPicked: style == .clean) {
                        if style != .clean { app.notHereYet("This chat style") }
                    }
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: 640, alignment: .leading)
        }
    }
}

/// The themes to pick from.
struct ModeCards: View {
    let app: AppModel

    var body: some View {
        HStack(spacing: 10) {
            ForEach([ThemeMode.system, .dark, .light], id: \.self) { mode in
                ModeCard(mode: mode, isPicked: app.theme == mode) { app.setTheme(mode) }
            }
        }
    }
}

/// `transition: border-color .15s ease, background .15s ease`
private let fades = Motion.Easing.ease.animation(0.15)

/// A theme to pick.
private struct ModeCard: View {
    let mode: ThemeMode
    let isPicked: Bool
    let pick: @MainActor () -> Void

    @Environment(\.look) private var look

    private var name: String {
        switch mode {
        case .system: "System"
        case .dark: "Dark"
        case .light: "Light"
        }
    }

    var body: some View {
        Press(name, radius: 12, action: pick) { _ in
            VStack(spacing: 8) {
                preview
                HStack(spacing: 5) {
                    if isPicked { Icon(.check, 12, stroke: 2.6) }
                    Line(name, 12.5, isPicked ? .semibold : .medium)
                }
                .foregroundStyle(isPicked ? look.high : look.med)
            }
            .padding(8)
            .frame(maxWidth: .infinity)
            .onCard(
                radius: 12, look.theme.color.surface.secondary.opacity(isPicked ? 1 : 0),
                line: isPicked ? look.high : look.line
            )
            .moves(fades, with: isPicked)
        }
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    /// The app in small, in the theme's colours.
    private var preview: some View {
        HStack(spacing: 0) {
            if mode != .light { Swatch(isDark: true) }
            if mode != .dark { Swatch(isDark: false) }
        }
        .frame(height: 78)
        .clipShape(box(8))
        .onCard(radius: 9, .clear, line: rgb(0x808080, 0x2e / 255))
    }
}

private struct Swatch: View {
    let isDark: Bool

    var body: some View {
        let ink = isDark ? Color.white : .black
        let dim = ink.opacity(isDark ? 0.22 : 0.16)
        VStack(alignment: .leading, spacing: 5) {
            box(3).fill(ink.opacity(isDark ? 0.55 : 0.45)).frame(width: 16, height: 5)
            Bar(height: 5, color: ink.opacity(isDark ? 0.82 : 0.78), share: 0.78)
            Bar(height: 4, color: dim, share: 0.92)
            Bar(height: 4, color: dim, share: 0.58)
        }
        .padding(.horizontal, 11)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .background(rgb(isDark ? 0x161618 : 0xfbfbfc))
    }
}

/// A line of what a preview shows, which takes this `share` of the width.
private struct Bar: View {
    let height: CGFloat
    let color: Color
    let share: CGFloat
    var radius: CGFloat = 3
    /// It is at the end of its line.
    var isLast = false

    var body: some View {
        GeometryReader { place in
            box(radius)
                .fill(color)
                .frame(width: place.size.width * share, height: height)
                .frame(width: place.size.width, alignment: isLast ? .trailing : .leading)
        }
        .frame(height: height)
    }
}

/// How a chat reads.
private enum ChatStyle: CaseIterable {
    case reading, clean, focused

    var name: String {
        switch self {
        case .reading: "Reading"
        case .clean: "Clean"
        case .focused: "Focused"
        }
    }

    var hint: String {
        switch self {
        case .reading: "Serif text in a narrow column, each turn's steps in one line"
        case .clean: "Sans text with every step shown inline"
        case .focused: "Each turn's work in one \"Worked for…\" card"
        }
    }
}

private struct StyleCard: View {
    let style: ChatStyle
    let isPicked: Bool
    let pick: @MainActor () -> Void

    @Environment(\.look) private var look

    var body: some View {
        Press(style.name, radius: 12, action: pick) { isHovered in
            let edge = isPicked ? look.high : isHovered ? look.theme.color.border.strong : look.line
            VStack(alignment: .leading, spacing: 4) {
                preview
                Line(style.name, 13, .semibold).foregroundStyle(look.high).padding(.top, 6)
                Paragraph(style.hint, 11.5, leading: 1.45).foregroundStyle(look.low)
            }
            .multilineTextAlignment(.leading)
            .padding(.top, 10)
            .padding(.horizontal, 10)
            .padding(.bottom, 12)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .onCard(radius: 12, look.ink(isPicked ? 0.025 : 0), line: edge)
            .moves(fades, with: edge)
        }
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    /// A chat in small (`.csp-prev`).
    private var preview: some View {
        let isReading = style == .reading
        let (height, color): (CGFloat, Color) = isReading ? (5, look.ink(0.22)) : (4, look.ink(0.16))
        return VStack(alignment: .leading, spacing: 6) {
            Bar(height: 11, color: look.theme.color.surface.secondary, share: 0.42, radius: 6, isLast: true)
            work
            VStack(spacing: 5) {
                Bar(height: height, color: color, share: 1)
                Bar(height: height, color: color, share: 1)
                Bar(height: height, color: color, share: 0.62)
            }
        }
        .padding(.vertical, 10)
        .padding(.horizontal, isReading ? 22 : 12)
        .frame(maxWidth: .infinity, minHeight: 90, maxHeight: 90, alignment: .topLeading)
        .onCard(radius: 8, look.theme.color.surface.card, line: look.line)
    }

    @ViewBuilder private var work: some View {
        let faint = look.ink(0.1)
        switch style {
        case .reading: Bar(height: 4, color: faint, share: 0.46)
        case .clean:
            VStack(spacing: 3) {
                Bar(height: 3, color: faint, share: 0.55)
                Bar(height: 3, color: faint, share: 0.4)
                Bar(height: 3, color: faint, share: 0.55)
            }
        case .focused:
            HStack(spacing: 5) {
                box(2).fill(look.ink(0.16)).frame(width: 6, height: 6)
                Bar(height: 3, color: look.ink(0.12), share: 0.45)
            }
            .padding(.vertical, 4)
            .padding(.horizontal, 6)
            .onCard(radius: 5, .clear, line: look.line)
        }
    }
}

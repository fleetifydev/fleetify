import SwiftUI

/// The design's values for how the window looks, light or dark, with the names
/// the design calls its greys by.
struct Look: Equatable {
    let isDark: Bool

    var theme: Theme { isDark ? .dark : .light }

    /// Text: the title of what is open, a row, a second line, a hint.
    var high: Color { theme.color.text.primary }
    var med: Color { theme.color.text.secondary }
    var low: Color { theme.color.text.tertiary }
    var dim: Color { theme.color.text.dim }
    var ghost: Color { theme.color.text.ghost }

    /// What is on the page: a card, and one that is a little darker.
    var srf: Color { theme.color.surface.hover }
    var srf2: Color { theme.color.surface.active }
    /// Lines on the page.
    var line: Color { theme.color.border.subtle }
    var cardLine: Color { theme.color.border.sidebar }

    /// The text's own colour, this strong: what hovers, edges and lines are
    /// made of.
    func ink(_ opacity: Double) -> Color { theme.color.ink.opacity(opacity) }

    func pick<Value>(dark: Value, light: Value) -> Value { isDark ? dark : light }

    /// The lines on the sidebar.
    var sidebarLine: Color { ink(pick(dark: 0.1, light: 0.11)) }
}

extension EnvironmentValues {
    var look: Look { Look(isDark: colorScheme == .dark) }
}

/// A colour of the design that no token has, from `0xRRGGBB`.
func rgb(_ hex: UInt32, _ opacity: Double = 1) -> Color {
    Color(
        .sRGB,
        red: Double((hex >> 16) & 0xff) / 255,
        green: Double((hex >> 8) & 0xff) / 255,
        blue: Double(hex & 0xff) / 255,
        opacity: opacity
    )
}

/// A box with CSS's corners: arcs of a circle, not Apple's softer ones.
func box(_ radius: CGFloat) -> RoundedRectangle {
    RoundedRectangle(cornerRadius: radius, style: .circular)
}

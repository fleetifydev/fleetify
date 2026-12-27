import SwiftUI

/// A row of a menu. The two kinds of menu have rows of their own size.
struct MenuRow: View {
    enum Kind {
        /// Words only (`.ctx-row`).
        case words
        /// Each with an icon (`.account-menu button`).
        case icons
    }

    /// What is at its end.
    enum End: Equatable {
        /// The letter or key that does the same, or what is picked.
        case key(String)
        /// How many, or what is picked, a little larger.
        case note(String)
        /// It leads to a page of the menu.
        case more
        /// It leads out of the app.
        case out
        /// It is what is picked.
        case tick
    }

    let name: String
    let kind: Kind
    let icon: Glyph?
    let ends: [End]
    let isDanger: Bool
    let isBack: Bool
    let action: @MainActor () -> Void

    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    init(
        _ name: String,
        _ kind: Kind = .words,
        icon: Glyph? = nil,
        ends: [End] = [],
        isDanger: Bool = false,
        isBack: Bool = false,
        action: @escaping @MainActor () -> Void
    ) {
        self.name = name
        self.kind = kind
        self.icon = icon
        self.ends = ends
        self.isDanger = isDanger
        self.isBack = isBack
        self.action = action
    }

    /// Leads back to the menu's first page, whose row it was.
    static func back(_ name: String, _ kind: Kind = .words, action: @escaping @MainActor () -> Void) -> MenuRow {
        MenuRow(name, kind, isBack: true, action: action)
    }

    private var isWords: Bool { kind == .words }

    var body: some View {
        Press(name, radius: 7, action: action) { isHovered in
            HStack(spacing: isBack && isWords ? 6 : isWords ? 8 : 10) {
                if isBack {
                    Icon(.chevronLeft, isWords ? 15 : 16, stroke: isWords ? 2 : 1.75)
                        .foregroundStyle(isWords ? look.dim : look.ink(0.8))
                        .frame(width: isWords ? 15 : 18)
                } else if let icon {
                    Icon(icon, 16, stroke: 1.75).foregroundStyle(look.ink(0.8)).frame(width: 18)
                }
                Words(name, 13.5, isBack ? .semibold : .regular)
                    .foregroundStyle(color)
                    .frame(maxWidth: .infinity, alignment: .leading)
                ForEach(Array(ends.enumerated()), id: \.offset) { _, end in
                    show(end)
                }
            }
            .padding(.leading, isBack && isWords ? 6 : isWords ? 10 : 9)
            .padding(.trailing, isWords ? 10 : 9)
            .frame(height: isWords ? 30 : 28)
            .background(box(7).fill(look.ink(isHovered ? 0.085 : 0)))
        }
    }

    private var color: Color {
        if !isEnabled { return look.ghost }
        if isDanger { return look.pick(dark: rgb(0xe5735f), light: rgb(0xd0453a)) }
        return look.ink(0.92)
    }

    @ViewBuilder
    private func show(_ end: End) -> some View {
        switch end {
        case .key(let key):
            Words(key, isWords ? 12 : 12.5, spacing: isWords ? 0 : 0.03).foregroundStyle(look.dim).fixedSize()
        case .note(let note):
            Words(note, 12.5).foregroundStyle(look.dim).fixedSize()
        case .more:
            Icon(.chevronRight, 14).foregroundStyle(look.dim).padding(.leading, isWords ? -2 : -4)
        case .out:
            Icon(.arrowUpRight, 14).foregroundStyle(look.dim)
        case .tick:
            Icon(.check, 14).foregroundStyle(look.high)
        }
    }
}

/// The line between two parts of a menu.
struct MenuLine: View {
    var kind = MenuRow.Kind.words

    @Environment(\.look) private var look

    var body: some View {
        Rectangle()
            .fill(look.ink(0.13))
            .frame(height: 0.5)
            .padding(.vertical, 5)
            .padding(.horizontal, kind == .words ? 10 : 9)
    }
}

/// A page of a menu. One that the menu turns to comes in from the right.
struct MenuPageView<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 0) { content }
            .comesIn(Motion.Easing.settle.animation(0.18), from: CGSize(width: 6, height: 0))
    }
}

extension View {
    /// What the menus of a session and of the list, and a session's card, are on.
    func float(_ look: Look) -> some View {
        let color = look.theme.color.surface.float
        let cast = TokenShadow(.black.opacity(0.45), y: 14, blur: 36, spread: -10)
        return background(box(12).fill(color))
            .shadows(look.theme.shadow.floatRing + [cast], radius: 12)
    }
}

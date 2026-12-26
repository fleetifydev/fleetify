import AppKit
import SwiftUI

/// Something to press, drawn by `content`, which is told whether the pointer is
/// over it. It has none of macOS's own look of a button.
struct Press<Content: View>: View {
    /// What it is called where it can't be seen.
    let name: String
    let radius: CGFloat
    let ring: Ring
    /// Shows after the pointer rests on it.
    let hint: String?
    /// The pointer's shape over it.
    let pointer: Pointer
    let action: @MainActor () -> Void
    @ViewBuilder let content: (Bool) -> Content

    /// What shows that the keyboard is on it.
    enum Ring {
        /// macOS's own.
        case system
        /// The design's, a point outside of it.
        case own
        /// The composer's, which is fainter.
        case soft
        /// The settings', in the accent's colour and right around it.
        case accent

        fileprivate var width: CGFloat { self == .accent ? 3 : 2 }

        /// How far its outer edge is from what it is around.
        fileprivate var away: CGFloat { self == .soft ? 2 : 3 }

        fileprivate func color(_ look: Look) -> Color {
            switch self {
            case .accent: look.theme.color.tint.opacity(0.45)
            case .soft: look.ink(0.16)
            case .system, .own: look.ink(0.35)
            }
        }
    }

    @State private var isHovered = false
    @FocusState private var isFocused: Bool
    @Environment(\.look) private var look
    @Environment(\.isEnabled) private var isEnabled

    init(
        _ name: String,
        radius: CGFloat,
        ring: Ring = .system,
        hint: String? = nil,
        pointer: Pointer = .hand,
        action: @escaping @MainActor () -> Void,
        @ViewBuilder content: @escaping (Bool) -> Content
    ) {
        self.name = name
        self.radius = radius
        self.ring = ring
        self.hint = hint
        self.pointer = pointer
        self.action = action
        self.content = content
    }

    var body: some View {
        Button(action: action) {
            content(isHovered && isEnabled)
                .contentShape(Rectangle())
                .contentShape(.focusEffect, box(radius))
        }
        .buttonStyle(Bare())
        .focused($isFocused)
        .focusEffectDisabled(ring != .system)
        .overlay {
            if isFocused && ring != .system {
                box(radius + ring.away)
                    .strokeBorder(ring.color(look), lineWidth: ring.width)
                    .padding(-ring.away)
                    .allowsHitTesting(false)
            }
        }
        .onHover { isHovered = $0 }
        .pointer(isEnabled ? pointer : .arrow)
        .help(hint ?? "")
        .accessibilityLabel(name)
    }
}

/// Only what it holds, pressed or not.
private struct Bare: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
    }
}

enum Pointer {
    case arrow
    /// Over what can be pressed, as in a browser.
    case hand
    /// Over an edge that moves sideways.
    case column
    /// Over one that moves up and down.
    case row

    @available(macOS 15, *)
    fileprivate var style: PointerStyle {
        switch self {
        case .arrow: .default
        case .hand: .link
        case .column: .columnResize
        case .row: .rowResize
        }
    }
}

extension View {
    /// The pointer's shape over this. `nil` leaves it to what is in here.
    @ViewBuilder
    func pointer(_ shape: Pointer?) -> some View {
        if #available(macOS 15, *) {
            // Not a view of its own for each shape: another shape would make
            // what it is over anew, without the keyboard or what moves in it.
            pointerStyle(shape?.style)
        } else {
            onContinuousHover { phase in
                guard let shape else { return }
                switch (phase, shape) {
                case (.active, .hand): NSCursor.pointingHand.set()
                case (.active, .column): NSCursor.resizeLeftRight.set()
                case (.active, .row): NSCursor.resizeUpDown.set()
                default: NSCursor.arrow.set()
                }
            }
        }
    }
}

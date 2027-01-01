// Written by `cargo run -p fleetify-tokens` from crates/fleetify-tokens/tokens. Don't edit.

import SwiftUI

/// A shadow, measured as CSS measures it: SwiftUI's `radius` is half of `blur`.
struct TokenShadow: Equatable {
    let color: Color
    let x: CGFloat
    let y: CGFloat
    let blur: CGFloat
    let spread: CGFloat
    /// Drawn inside the box instead of around it.
    let inset: Bool
}

/// A timing curve: CSS `cubic-bezier(x1, y1, x2, y2)`.
struct TokenCurve: Equatable {
    let x1: Double
    let y1: Double
    let x2: Double
    let y2: Double

    /// The curve over `duration`, in seconds.
    func animation(_ duration: TimeInterval) -> Animation {
        .timingCurve(x1, y1, x2, y2, duration: duration)
    }
}

extension Color {
    /// A colour from `0xRRGGBB` in sRGB.
    fileprivate init(hex: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xff) / 255,
            green: Double((hex >> 8) & 0xff) / 255,
            blue: Double(hex & 0xff) / 255,
            opacity: opacity
        )
    }
}

/// A theme's colours and shadows.
struct Theme: Equatable {
    let color: ThemeColor
    let shadow: ThemeShadow
}

struct ThemeColor: Equatable {
    let text: ThemeColorText
    let surface: ThemeColorSurface
    let border: ThemeColorBorder
    let button: ThemeColorButton
    let error: ThemeColorError
    let status: ThemeColorStatus
    let merge: ThemeColorMerge
    /// The mark of a verified source. CSS: `--c-official`.
    let official: Color
    /// Calm blue (docs/BRAND.md). Never a status colour. CSS: `--m-brand`, `--backdrop-light`.
    let brand: Color
    /// The accent of focus and selection: the brand colour, or on macOS the desktop picture's hue. CSS: `--m-tint`.
    let tint: Color
    let selection: ThemeColorSelection
    /// The light in the window's corner: `brand`, or on macOS the desktop picture's colour, this strong. CSS: `--app-light-a`.
    let glow: Color
    /// Black on light, white on dark. The design draws its washes and hairlines with it, at a few percent. CSS: `--fg-rgb`.
    let ink: Color
    let fleet: ThemeColorFleet
    let files: ThemeColorFiles
    let terminal: ThemeColorTerminal
}

struct ThemeColorText: Equatable {
    /// Titles, values and the solid fill of a main button. CSS: `--c-high`, `--c-fg`, `--foreground`.
    let primary: Color
    /// Labels and names. CSS: `--c-med`.
    let secondary: Color
    /// Meta lines and hints. CSS: `--c-low`.
    let tertiary: Color
    /// Times and small notes. CSS: `--c-dim`.
    let dim: Color
    /// The faintest text, and decoration. CSS: `--c-ghost`.
    let ghost: Color
    /// CSS: `--muted-foreground`.
    let muted: Color
    /// The page's own text colour, which anything without one inherits. CSS: `--m-text`.
    let page: Color
    /// CSS: `--m-text-2`.
    let pageSecondary: Color
    /// CSS: `--m-text-3`.
    let pageTertiary: Color
}

struct ThemeColorSurface: Equatable {
    /// The window's background. CSS: `--background`, `--m-bg`.
    let page: Color
    /// The chat and the pages beside the sidebar. CSS: `--card`.
    let card: Color
    /// The sidebar, and the composer, which is one family with it. CSS: `--sidebar`, `--chat-input-bg`.
    let sidebar: Color
    /// Menus and dialogs. CSS: `--popover`.
    let popover: Color
    /// Panels that float over a page. CSS: `--float-bg`.
    let float: Color
    /// CSS: `--secondary`.
    let secondary: Color
    /// CSS: `--accent`.
    let accent: Color
    /// Under the pointer. CSS: `--c-srf`.
    let hover: Color
    /// Selected or pressed. CSS: `--c-srf2`.
    let active: Color
    /// Code blocks. CSS: `--code-bg`.
    let code: Color
}

struct ThemeColorBorder: Equatable {
    /// Dividers and the edges of fields. CSS: `--c-brd`.
    let subtle: Color
    /// Edges of what is active or focused. CSS: `--c-brd2`.
    let strong: Color
    /// An edge that is given no colour of its own. CSS: `--border`.
    let control: Color
    /// CSS: `--sidebar-border`.
    let sidebar: Color
    /// CSS: `--ring`.
    let focus: Color
}

struct ThemeColorButton: Equatable {
    /// CSS: `--primary`.
    let primary: Color
    /// Text on `button.primary`. CSS: `--primary-foreground`.
    let onPrimary: Color
    /// CSS: `--onb-btn-bg`.
    let onboarding: Color
    /// Text on `button.onboarding`. CSS: `--onb-btn-fg`.
    let onOnboarding: Color
}

struct ThemeColorError: Equatable {
    /// CSS: `--c-err`.
    let text: Color
    /// CSS: `--c-err-bg`.
    let surface: Color
}

struct ThemeColorStatus: Equatable {
    /// A session at work. A status colour keeps this one meaning (docs/BRAND.md).
    let running: Color
    /// A session that waits for the user.
    let waiting: Color
    /// A session that failed. Messages about an error use `error`.
    let failed: Color
}

struct ThemeColorMerge: Equatable {
    /// The Merge action. CSS: `--pr-merge`.
    let normal: Color
    /// CSS: `--pr-merge-hover`.
    let hover: Color
}

struct ThemeColorSelection: Equatable {
    /// Selected text: `tint`, this strong. CSS: `--selection-bg`.
    let normal: Color
    /// Selected text on something with a background of its own. CSS: `--selection-bg-soft`.
    let soft: Color
}

struct ThemeColorFleet: Equatable {
    /// A card on the Fleet map. CSS: `--fr-card-bg`.
    let card: Color
    /// CSS: `--fr-card-line`.
    let cardLine: Color
}

struct ThemeColorFiles: Equatable {
    /// CSS: `--fx-mod`.
    let modified: Color
    /// CSS: `--fx-new`.
    let new: Color
}

struct ThemeColorTerminal: Equatable {
    /// CSS: `--xt-fg`.
    let text: Color
    /// CSS: `--xt-caret`.
    let caret: Color
}

struct ThemeShadow: Equatable {
    /// A menu that opens upwards from the composer.
    let menu: [TokenShadow]
    /// A dialog with a form or a list.
    let dialog: [TokenShadow]
    /// A question, or a step of an installation.
    let confirm: [TokenShadow]
    /// The git dialogs.
    let review: [TokenShadow]
    /// The knob of a switch, a segment that is on.
    let knob: [TokenShadow]
    let knobSoft: [TokenShadow]
    /// The light on the upper edge of the composer and of cards in the chat.
    let topLight: [TokenShadow]
    /// The edge of a panel that floats over a page. CSS: `--float-ring`.
    let floatRing: [TokenShadow]
    /// Under a card on the Fleet map. CSS: `--fr-card-depth`.
    let fleetCard: [TokenShadow]
}

extension Theme {
    static let light = Theme(
        color: ThemeColor(
            text: ThemeColorText(
                primary: Color(hex: 0x111111),
                secondary: Color(hex: 0x2a2a2a),
                tertiary: Color(hex: 0x444444),
                dim: Color(hex: 0x636363),
                ghost: Color(hex: 0x888888),
                muted: Color(hex: 0x5f6168),
                page: Color(hex: 0x1f1f1f),
                pageSecondary: Color(hex: 0x737373),
                pageTertiary: Color(hex: 0xb3b3b3)
            ),
            surface: ThemeColorSurface(
                page: Color(hex: 0xffffff),
                card: Color(hex: 0xf7f7f8),
                sidebar: Color(hex: 0xe3e4e7),
                popover: Color(hex: 0xffffff),
                float: Color(hex: 0xebebed),
                secondary: Color(hex: 0xebebec),
                accent: Color(hex: 0xe4e4e6),
                hover: Color(hex: 0xf2f2f2),
                active: Color(hex: 0xe8e8e8),
                code: Color(hex: 0xf0f1f3)
            ),
            border: ThemeColorBorder(
                subtle: Color(hex: 0xe0e0e0),
                strong: Color(hex: 0xc7c7c7),
                control: Color(hex: 0xd9d9dc),
                sidebar: Color(hex: 0xd2d3d6),
                focus: Color(hex: 0x888888)
            ),
            button: ThemeColorButton(
                primary: Color(hex: 0x111111),
                onPrimary: Color(hex: 0xffffff),
                onboarding: Color(hex: 0x52525b),
                onOnboarding: Color(hex: 0xffffff)
            ),
            error: ThemeColorError(
                text: Color(hex: 0xdc2626),
                surface: Color(hex: 0xdc2626, opacity: 0.05)
            ),
            status: ThemeColorStatus(
                running: Color(hex: 0x4ade80),
                waiting: Color(hex: 0xfb923c),
                failed: Color(hex: 0xf87171)
            ),
            merge: ThemeColorMerge(
                normal: Color(hex: 0x8b5cf6),
                hover: Color(hex: 0xa78bfa)
            ),
            official: Color(hex: 0x16a34a),
            brand: Color(hex: 0x3d6ad6),
            tint: Color(hex: 0x3d6ad6),
            selection: ThemeColorSelection(
                normal: Color(hex: 0x3d6ad6, opacity: 0.15),
                soft: Color(hex: 0x3d6ad6, opacity: 0.1)
            ),
            glow: Color(hex: 0x3d6ad6, opacity: 0.06),
            ink: Color(hex: 0x000000),
            fleet: ThemeColorFleet(
                card: Color(hex: 0xffffff),
                cardLine: Color(hex: 0x000000, opacity: 0.08)
            ),
            files: ThemeColorFiles(
                modified: Color(hex: 0xa8730c),
                new: Color(hex: 0x2f8a4f)
            ),
            terminal: ThemeColorTerminal(
                text: Color(hex: 0x1f2328),
                caret: Color(hex: 0x1f6feb)
            )
        ),
        shadow: ThemeShadow(
            menu: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.42), x: 0, y: -8, blur: 28, spread: 0, inset: false)],
            dialog: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.4), x: 0, y: 20, blur: 60, spread: 0, inset: false)],
            confirm: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.45), x: 0, y: 20, blur: 50, spread: 0, inset: false), TokenShadow(color: Color(hex: 0x000000, opacity: 0.25), x: 0, y: 4, blur: 12, spread: 0, inset: false)],
            review: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.5), x: 0, y: 18, blur: 48, spread: 0, inset: false)],
            knob: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.25), x: 0, y: 1, blur: 2, spread: 0, inset: false)],
            knobSoft: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.15), x: 0, y: 1, blur: 2, spread: 0, inset: false)],
            topLight: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.04), x: 0, y: 1, blur: 0, spread: 0, inset: true)],
            floatRing: [TokenShadow(color: Color(hex: 0xc7c7c7), x: 0, y: 0, blur: 0, spread: 1, inset: false)],
            fleetCard: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.05), x: 0, y: 1, blur: 2, spread: 0, inset: false), TokenShadow(color: Color(hex: 0x000000, opacity: 0.25), x: 0, y: 10, blur: 28, spread: -18, inset: false)]
        )
    )
    static let dark = Theme(
        color: ThemeColor(
            text: ThemeColorText(
                primary: Color(hex: 0xf0f0f0),
                secondary: Color(hex: 0xd4d4d4),
                tertiary: Color(hex: 0xb0b0b0),
                dim: Color(hex: 0x808080),
                ghost: Color(hex: 0x5a5a5a),
                muted: Color(hex: 0x6f6f6f),
                page: Color(hex: 0xf0f0f0),
                pageSecondary: Color(hex: 0x909090),
                pageTertiary: Color(hex: 0x555555)
            ),
            surface: ThemeColorSurface(
                page: Color(hex: 0x0c0c0c),
                card: Color(hex: 0x0c0c0c),
                sidebar: Color(hex: 0x121212),
                popover: Color(hex: 0x161616),
                float: Color(hex: 0x101010),
                secondary: Color(hex: 0x141414),
                accent: Color(hex: 0x1f1f1f),
                hover: Color(hex: 0x202020),
                active: Color(hex: 0x2a2a2a),
                code: Color(hex: 0x0e0e0e)
            ),
            border: ThemeColorBorder(
                subtle: Color(hex: 0x1f1f1f),
                strong: Color(hex: 0x2a2a2a),
                control: Color(hex: 0x1f1f1f),
                sidebar: Color(hex: 0x1f1f1f),
                focus: Color(hex: 0x404040)
            ),
            button: ThemeColorButton(
                primary: Color(hex: 0xebebeb),
                onPrimary: Color(hex: 0x0a0a0a),
                onboarding: Color(hex: 0xffffff),
                onOnboarding: Color(hex: 0x0a0a0a)
            ),
            error: ThemeColorError(
                text: Color(hex: 0xf87171),
                surface: Color(hex: 0xf87171, opacity: 0.1)
            ),
            status: ThemeColorStatus(
                running: Color(hex: 0x4ade80),
                waiting: Color(hex: 0xfb923c),
                failed: Color(hex: 0xf87171)
            ),
            merge: ThemeColorMerge(
                normal: Color(hex: 0xc4b5fd),
                hover: Color(hex: 0xddd6fe)
            ),
            official: Color(hex: 0x4ade80),
            brand: Color(hex: 0x6f8fe8),
            tint: Color(hex: 0x6f8fe8),
            selection: ThemeColorSelection(
                normal: Color(hex: 0x6f8fe8, opacity: 0.22),
                soft: Color(hex: 0x6f8fe8, opacity: 0.14)
            ),
            glow: Color(hex: 0x6f8fe8, opacity: 0.11),
            ink: Color(hex: 0xffffff),
            fleet: ThemeColorFleet(
                card: Color(hex: 0x151515),
                cardLine: Color(hex: 0xffffff, opacity: 0.07)
            ),
            files: ThemeColorFiles(
                modified: Color(hex: 0xe0b367),
                new: Color(hex: 0x73c991)
            ),
            terminal: ThemeColorTerminal(
                text: Color(hex: 0xe4e4e4),
                caret: Color(hex: 0x4f8ff7)
            )
        ),
        shadow: ThemeShadow(
            menu: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.42), x: 0, y: -8, blur: 28, spread: 0, inset: false)],
            dialog: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.4), x: 0, y: 20, blur: 60, spread: 0, inset: false)],
            confirm: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.45), x: 0, y: 20, blur: 50, spread: 0, inset: false), TokenShadow(color: Color(hex: 0x000000, opacity: 0.25), x: 0, y: 4, blur: 12, spread: 0, inset: false)],
            review: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.5), x: 0, y: 18, blur: 48, spread: 0, inset: false)],
            knob: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.25), x: 0, y: 1, blur: 2, spread: 0, inset: false)],
            knobSoft: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.15), x: 0, y: 1, blur: 2, spread: 0, inset: false)],
            topLight: [TokenShadow(color: Color(hex: 0xffffff, opacity: 0.04), x: 0, y: 1, blur: 0, spread: 0, inset: true)],
            floatRing: [TokenShadow(color: Color(hex: 0xffffff, opacity: 0.1), x: 0, y: 0, blur: 0, spread: 1, inset: false)],
            fleetCard: [TokenShadow(color: Color(hex: 0x000000, opacity: 0.8), x: 0, y: 10, blur: 30, spread: -18, inset: false)]
        )
    )
}

/// Type. A step of a scale is a value that at least five files of the web UI of 0.4.0 used, named by that value; one that belongs to a single screen comes with the screen.
enum Typography {
    enum Family {
        /// Geist ships with the app; the rest is what stands in for it. CSS: `--font-sans`.
        static let sans: [String] = ["Geist Variable", "-apple-system", "BlinkMacSystemFont", "sans-serif"]
        /// The system's own monospace where it has one: the app ships none. CSS: `--font-mono`.
        static let mono: [String] = ["SF Mono", "Geist Mono", "ui-monospace", "Menlo", "monospace"]
    }

    enum Body {
        /// Text that is given no size of its own.
        static let size: CGFloat = 13
        static let leading: CGFloat = 1.5
    }

    enum Size {
        static let s9: CGFloat = 9
        static let s9_5: CGFloat = 9.5
        static let s10: CGFloat = 10
        static let s10_5: CGFloat = 10.5
        static let s11: CGFloat = 11
        static let s11_5: CGFloat = 11.5
        static let s12: CGFloat = 12
        static let s12_5: CGFloat = 12.5
        static let s13: CGFloat = 13
        static let s13_5: CGFloat = 13.5
        static let s14: CGFloat = 14
        static let s15: CGFloat = 15
        static let s16: CGFloat = 16
        static let s18: CGFloat = 18
    }

    enum Weight {
        static let regular: Font.Weight = .regular
        static let medium: Font.Weight = .medium
        static let semibold: Font.Weight = .semibold
        static let bold: Font.Weight = .bold
    }

    /// Line height, as a multiple of the size. Named in hundredths.
    enum Leading {
        static let l100: CGFloat = 1
        static let l120: CGFloat = 1.2
        static let l130: CGFloat = 1.3
        static let l135: CGFloat = 1.35
        static let l140: CGFloat = 1.4
        static let l145: CGFloat = 1.45
        static let l150: CGFloat = 1.5
        static let l155: CGFloat = 1.55
        static let l160: CGFloat = 1.6
        static let l165: CGFloat = 1.65
        static let l170: CGFloat = 1.7
    }

    /// Letter-spacing as a part of the size (CSS `em`). Named in thousandths.
    enum Tracking {
        static let minus25: CGFloat = -0.025
        static let minus10: CGFloat = -0.01
        static let minus5: CGFloat = -0.005
        static let plus20: CGFloat = 0.02
        static let plus40: CGFloat = 0.04
        static let plus60: CGFloat = 0.06
        static let plus80: CGFloat = 0.08
        static let plus100: CGFloat = 0.1
        static let plus120: CGFloat = 0.12
    }

    /// Letter-spacing that doesn't grow with the size.
    enum TrackingPx {
        static let t0_3: CGFloat = 0.3
        static let t0_4: CGFloat = 0.4
        static let t0_5: CGFloat = 0.5
        static let t0_6: CGFloat = 0.6
    }

    /// The chat's three styles. Every size here is multiplied by the user's text size for the chat.
    enum Chat {
        enum Clean {
            /// CSS: `--chat-col`.
            static let column: CGFloat = 780
            /// CSS: `--md-size`.
            static let size: CGFloat = 15
            /// CSS: `--md-lh`.
            static let leading: CGFloat = 1.7
            /// CSS: `--md-gap`.
            static let gap: CGFloat = 16
            /// CSS: `--md-h1`.
            static let h1: CGFloat = 20
            /// CSS: `--md-h2`.
            static let h2: CGFloat = 17
            /// CSS: `--md-h3`.
            static let h3: CGFloat = 15
            /// CSS: `--um-size`.
            static let ownSize: CGFloat = 14.5
        }

        enum Reading {
            /// CSS: `--chat-col`.
            static let column: CGFloat = 700
            /// CSS: `--md-size`.
            static let size: CGFloat = 16.5
            /// CSS: `--md-lh`.
            static let leading: CGFloat = 1.72
            /// CSS: `--md-gap`.
            static let gap: CGFloat = 18
            /// CSS: `--md-h1`.
            static let h1: CGFloat = 23
            /// CSS: `--md-h2`.
            static let h2: CGFloat = 19.5
            /// CSS: `--md-h3`.
            static let h3: CGFloat = 17
            /// CSS: `--um-size`.
            static let ownSize: CGFloat = 15
            /// CSS: `--md-font`.
            static let family: [String] = ["Tiempos Text", "Iowan Old Style", "Charter", "Source Serif 4", "Georgia", "serif"]
        }

        enum Focused {
            /// CSS: `--chat-col`.
            static let column: CGFloat = 760
            /// CSS: `--md-size`.
            static let size: CGFloat = 15
            /// CSS: `--md-lh`.
            static let leading: CGFloat = 1.7
            /// CSS: `--md-gap`.
            static let gap: CGFloat = 16
            /// CSS: `--md-h1`.
            static let h1: CGFloat = 20
            /// CSS: `--md-h2`.
            static let h2: CGFloat = 17
            /// CSS: `--md-h3`.
            static let h3: CGFloat = 15
            /// CSS: `--um-size`.
            static let ownSize: CGFloat = 14.5
        }
    }

    /// The user's own message in the chat.
    enum Message {
        static let paddingY: CGFloat = 10
        static let paddingX: CGFloat = 15
        /// CSS: `--um-radius`.
        static let radius: CGFloat = 18
        /// CSS: `--um-gap`.
        static let gap: CGFloat = 28
        /// CSS: `--um-lh`.
        static let leading: CGFloat = 1.6
        /// A part of the column's width. CSS: `--um-max`.
        static let maxWidth: CGFloat = 0.82
    }
}

/// Gaps, padding and margins, in the steps at least twenty files of the web UI of 0.4.0 used.
enum Space {
    static let s1: CGFloat = 1
    static let s2: CGFloat = 2
    static let s3: CGFloat = 3
    static let s4: CGFloat = 4
    static let s5: CGFloat = 5
    static let s6: CGFloat = 6
    static let s7: CGFloat = 7
    static let s8: CGFloat = 8
    static let s9: CGFloat = 9
    static let s10: CGFloat = 10
    static let s11: CGFloat = 11
    static let s12: CGFloat = 12
    static let s13: CGFloat = 13
    static let s14: CGFloat = 14
    static let s16: CGFloat = 16
    static let s18: CGFloat = 18
    static let s20: CGFloat = 20
    static let s22: CGFloat = 22
    static let s24: CGFloat = 24
}

/// Corners, in the steps at least five files of the web UI of 0.4.0 used. A circle is half its own size, so it needs no step.
enum Radius {
    static let r1: CGFloat = 1
    static let r2: CGFloat = 2
    static let r3: CGFloat = 3
    static let r4: CGFloat = 4
    static let r5: CGFloat = 5
    static let r6: CGFloat = 6
    static let r7: CGFloat = 7
    static let r8: CGFloat = 8
    static let r9: CGFloat = 9
    static let r10: CGFloat = 10
    static let r12: CGFloat = 12
    static let r14: CGFloat = 14
    /// Ends that are always round.
    static let pill: CGFloat = 999
}

/// Motion. The policy for when anything moves is `MotionLevel` in src/lib.rs.
enum Motion {
    /// The steps at least five files of the web UI of 0.4.0 used. Most are a hover or a press; from 1000 on they are loops.
    enum Duration {
        static let ms80: TimeInterval = 0.08
        static let ms100: TimeInterval = 0.1
        static let ms120: TimeInterval = 0.12
        static let ms140: TimeInterval = 0.14
        static let ms150: TimeInterval = 0.15
        static let ms160: TimeInterval = 0.16
        static let ms180: TimeInterval = 0.18
        static let ms200: TimeInterval = 0.2
        static let ms220: TimeInterval = 0.22
        static let ms250: TimeInterval = 0.25
        static let ms260: TimeInterval = 0.26
        static let ms300: TimeInterval = 0.3
        static let ms1000: TimeInterval = 1
        static let ms1200: TimeInterval = 1.2
        static let ms1400: TimeInterval = 1.4
    }

    enum Easing {
        /// CSS `ease`: hovers and colour changes.
        static let ease: TokenCurve = TokenCurve(x1: 0.25, y1: 0.1, x2: 0.25, y2: 1)
        /// CSS `ease-in`.
        static let easeIn: TokenCurve = TokenCurve(x1: 0.42, y1: 0, x2: 1, y2: 1)
        /// CSS `ease-out`.
        static let easeOut: TokenCurve = TokenCurve(x1: 0, y1: 0, x2: 0.58, y2: 1)
        /// CSS `ease-in-out`: what breathes in a loop.
        static let easeInOut: TokenCurve = TokenCurve(x1: 0.42, y1: 0, x2: 0.58, y2: 1)
        /// Panels, sheets and what unfolds: quick away, long to rest.
        static let glide: TokenCurve = TokenCurve(x1: 0.32, y1: 0.72, x2: 0, y2: 1)
        /// The Fleet map's cards, and menus.
        static let settle: TokenCurve = TokenCurve(x1: 0.2, y1: 0.7, x2: 0.2, y2: 1)
        /// The Fleet island, and panels that slide in.
        static let snap: TokenCurve = TokenCurve(x1: 0.2, y1: 0.8, x2: 0.2, y2: 1)
        /// What comes in and stops softly.
        static let arrive: TokenCurve = TokenCurve(x1: 0.22, y1: 1, x2: 0.36, y2: 1)
        /// What moves from one place on the screen to another.
        static let standard: TokenCurve = TokenCurve(x1: 0.4, y1: 0, x2: 0.2, y2: 1)
        /// The opening of the app.
        static let emphasized: TokenCurve = TokenCurve(x1: 0.2, y1: 0, x2: 0, y2: 1)
        /// What goes away.
        static let leave: TokenCurve = TokenCurve(x1: 0.4, y1: 0, x2: 1, y2: 1)
    }

    /// The Fleet map.
    enum Fleet {
        /// The spring that carries a card to its place, for a mass of 1.
        static let springStiffness: CGFloat = 220
        /// Twice the root of the stiffness: no bounce.
        static let springDamping: CGFloat = 29.6648
        /// A card that comes in.
        static let appear: TimeInterval = 0.48
        /// A new step's light, from its card to the hub.
        static let spark: TimeInterval = 1.1
    }
}

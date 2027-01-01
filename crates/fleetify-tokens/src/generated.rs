// Written by `cargo run -p fleetify-tokens` from crates/fleetify-tokens/tokens. Don't edit.

use crate::Color;

/// A theme's colours and shadows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub color: ThemeColor,
    pub shadow: ThemeShadow,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColor {
    pub text: ThemeColorText,
    pub surface: ThemeColorSurface,
    pub border: ThemeColorBorder,
    pub button: ThemeColorButton,
    pub error: ThemeColorError,
    pub status: ThemeColorStatus,
    pub merge: ThemeColorMerge,
    /// The mark of a verified source. CSS: `--c-official`.
    pub official: Color,
    /// Calm blue (docs/BRAND.md). Never a status colour. CSS: `--m-brand`, `--backdrop-light`.
    pub brand: Color,
    /// The accent of focus and selection: the brand colour, or on macOS the desktop picture's hue. CSS: `--m-tint`.
    pub tint: Color,
    pub selection: ThemeColorSelection,
    /// The light in the window's corner: `brand`, or on macOS the desktop picture's colour, this strong. CSS: `--app-light-a`.
    pub glow: Color,
    /// Black on light, white on dark. The design draws its washes and hairlines with it, at a few percent. CSS: `--fg-rgb`.
    pub ink: Color,
    pub fleet: ThemeColorFleet,
    pub files: ThemeColorFiles,
    pub terminal: ThemeColorTerminal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorText {
    /// Titles, values and the solid fill of a main button. CSS: `--c-high`, `--c-fg`, `--foreground`.
    pub primary: Color,
    /// Labels and names. CSS: `--c-med`.
    pub secondary: Color,
    /// Meta lines and hints. CSS: `--c-low`.
    pub tertiary: Color,
    /// Times and small notes. CSS: `--c-dim`.
    pub dim: Color,
    /// The faintest text, and decoration. CSS: `--c-ghost`.
    pub ghost: Color,
    /// CSS: `--muted-foreground`.
    pub muted: Color,
    /// The page's own text colour, which anything without one inherits. CSS: `--m-text`.
    pub page: Color,
    /// CSS: `--m-text-2`.
    pub page_secondary: Color,
    /// CSS: `--m-text-3`.
    pub page_tertiary: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorSurface {
    /// The window's background. CSS: `--background`, `--m-bg`.
    pub page: Color,
    /// The chat and the pages beside the sidebar. CSS: `--card`.
    pub card: Color,
    /// The sidebar, and the composer, which is one family with it. CSS: `--sidebar`, `--chat-input-bg`.
    pub sidebar: Color,
    /// Menus and dialogs. CSS: `--popover`.
    pub popover: Color,
    /// Panels that float over a page. CSS: `--float-bg`.
    pub float: Color,
    /// CSS: `--secondary`.
    pub secondary: Color,
    /// CSS: `--accent`.
    pub accent: Color,
    /// Under the pointer. CSS: `--c-srf`.
    pub hover: Color,
    /// Selected or pressed. CSS: `--c-srf2`.
    pub active: Color,
    /// Code blocks. CSS: `--code-bg`.
    pub code: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorBorder {
    /// Dividers and the edges of fields. CSS: `--c-brd`.
    pub subtle: Color,
    /// Edges of what is active or focused. CSS: `--c-brd2`.
    pub strong: Color,
    /// An edge that is given no colour of its own. CSS: `--border`.
    pub control: Color,
    /// CSS: `--sidebar-border`.
    pub sidebar: Color,
    /// CSS: `--ring`.
    pub focus: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorButton {
    /// CSS: `--primary`.
    pub primary: Color,
    /// Text on `button.primary`. CSS: `--primary-foreground`.
    pub on_primary: Color,
    /// CSS: `--onb-btn-bg`.
    pub onboarding: Color,
    /// Text on `button.onboarding`. CSS: `--onb-btn-fg`.
    pub on_onboarding: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorError {
    /// CSS: `--c-err`.
    pub text: Color,
    /// CSS: `--c-err-bg`.
    pub surface: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorStatus {
    /// A session at work. A status colour keeps this one meaning (docs/BRAND.md).
    pub running: Color,
    /// A session that waits for the user.
    pub waiting: Color,
    /// A session that failed. Messages about an error use `error`.
    pub failed: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorMerge {
    /// The Merge action. CSS: `--pr-merge`.
    pub normal: Color,
    /// CSS: `--pr-merge-hover`.
    pub hover: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorSelection {
    /// Selected text: `tint`, this strong. CSS: `--selection-bg`.
    pub normal: Color,
    /// Selected text on something with a background of its own. CSS: `--selection-bg-soft`.
    pub soft: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorFleet {
    /// A card on the Fleet map. CSS: `--fr-card-bg`.
    pub card: Color,
    /// CSS: `--fr-card-line`.
    pub card_line: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorFiles {
    /// CSS: `--fx-mod`.
    pub modified: Color,
    /// CSS: `--fx-new`.
    pub new: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeColorTerminal {
    /// CSS: `--xt-fg`.
    pub text: Color,
    /// CSS: `--xt-caret`.
    pub caret: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeShadow {
    /// A menu that opens upwards from the composer.
    pub menu: &'static [crate::Shadow],
    /// A dialog with a form or a list.
    pub dialog: &'static [crate::Shadow],
    /// A question, or a step of an installation.
    pub confirm: &'static [crate::Shadow],
    /// The git dialogs.
    pub review: &'static [crate::Shadow],
    /// The knob of a switch, a segment that is on.
    pub knob: &'static [crate::Shadow],
    pub knob_soft: &'static [crate::Shadow],
    /// The light on the upper edge of the composer and of cards in the chat.
    pub top_light: &'static [crate::Shadow],
    /// The edge of a panel that floats over a page. CSS: `--float-ring`.
    pub float_ring: &'static [crate::Shadow],
    /// Under a card on the Fleet map. CSS: `--fr-card-depth`.
    pub fleet_card: &'static [crate::Shadow],
}

/// The light theme.
pub static LIGHT: Theme = Theme {
    color: ThemeColor {
        text: ThemeColorText {
            primary: Color::rgb(0x111111),
            secondary: Color::rgb(0x2a2a2a),
            tertiary: Color::rgb(0x444444),
            dim: Color::rgb(0x636363),
            ghost: Color::rgb(0x888888),
            muted: Color::rgb(0x5f6168),
            page: Color::rgb(0x1f1f1f),
            page_secondary: Color::rgb(0x737373),
            page_tertiary: Color::rgb(0xb3b3b3),
        },
        surface: ThemeColorSurface {
            page: Color::rgb(0xffffff),
            card: Color::rgb(0xf7f7f8),
            sidebar: Color::rgb(0xe3e4e7),
            popover: Color::rgb(0xffffff),
            float: Color::rgb(0xebebed),
            secondary: Color::rgb(0xebebec),
            accent: Color::rgb(0xe4e4e6),
            hover: Color::rgb(0xf2f2f2),
            active: Color::rgb(0xe8e8e8),
            code: Color::rgb(0xf0f1f3),
        },
        border: ThemeColorBorder {
            subtle: Color::rgb(0xe0e0e0),
            strong: Color::rgb(0xc7c7c7),
            control: Color::rgb(0xd9d9dc),
            sidebar: Color::rgb(0xd2d3d6),
            focus: Color::rgb(0x888888),
        },
        button: ThemeColorButton {
            primary: Color::rgb(0x111111),
            on_primary: Color::rgb(0xffffff),
            onboarding: Color::rgb(0x52525b),
            on_onboarding: Color::rgb(0xffffff),
        },
        error: ThemeColorError {
            text: Color::rgb(0xdc2626),
            surface: Color::rgba(0xdc2626, 0.05),
        },
        status: ThemeColorStatus {
            running: Color::rgb(0x4ade80),
            waiting: Color::rgb(0xfb923c),
            failed: Color::rgb(0xf87171),
        },
        merge: ThemeColorMerge {
            normal: Color::rgb(0x8b5cf6),
            hover: Color::rgb(0xa78bfa),
        },
        official: Color::rgb(0x16a34a),
        brand: Color::rgb(0x3d6ad6),
        tint: Color::rgb(0x3d6ad6),
        selection: ThemeColorSelection {
            normal: Color::rgba(0x3d6ad6, 0.15),
            soft: Color::rgba(0x3d6ad6, 0.1),
        },
        glow: Color::rgba(0x3d6ad6, 0.06),
        ink: Color::rgb(0x000000),
        fleet: ThemeColorFleet {
            card: Color::rgb(0xffffff),
            card_line: Color::rgba(0x000000, 0.08),
        },
        files: ThemeColorFiles {
            modified: Color::rgb(0xa8730c),
            new: Color::rgb(0x2f8a4f),
        },
        terminal: ThemeColorTerminal {
            text: Color::rgb(0x1f2328),
            caret: Color::rgb(0x1f6feb),
        },
    },
    shadow: ThemeShadow {
        menu: &[crate::Shadow { color: Color::rgba(0x000000, 0.42), x: 0.0, y: -8.0, blur: 28.0, spread: 0.0, inset: false }],
        dialog: &[crate::Shadow { color: Color::rgba(0x000000, 0.4), x: 0.0, y: 20.0, blur: 60.0, spread: 0.0, inset: false }],
        confirm: &[crate::Shadow { color: Color::rgba(0x000000, 0.45), x: 0.0, y: 20.0, blur: 50.0, spread: 0.0, inset: false }, crate::Shadow { color: Color::rgba(0x000000, 0.25), x: 0.0, y: 4.0, blur: 12.0, spread: 0.0, inset: false }],
        review: &[crate::Shadow { color: Color::rgba(0x000000, 0.5), x: 0.0, y: 18.0, blur: 48.0, spread: 0.0, inset: false }],
        knob: &[crate::Shadow { color: Color::rgba(0x000000, 0.25), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, inset: false }],
        knob_soft: &[crate::Shadow { color: Color::rgba(0x000000, 0.15), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, inset: false }],
        top_light: &[crate::Shadow { color: Color::rgba(0x000000, 0.04), x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, inset: true }],
        float_ring: &[crate::Shadow { color: Color::rgb(0xc7c7c7), x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, inset: false }],
        fleet_card: &[crate::Shadow { color: Color::rgba(0x000000, 0.05), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, inset: false }, crate::Shadow { color: Color::rgba(0x000000, 0.25), x: 0.0, y: 10.0, blur: 28.0, spread: -18.0, inset: false }],
    },
};

/// The dark theme.
pub static DARK: Theme = Theme {
    color: ThemeColor {
        text: ThemeColorText {
            primary: Color::rgb(0xf0f0f0),
            secondary: Color::rgb(0xd4d4d4),
            tertiary: Color::rgb(0xb0b0b0),
            dim: Color::rgb(0x808080),
            ghost: Color::rgb(0x5a5a5a),
            muted: Color::rgb(0x6f6f6f),
            page: Color::rgb(0xf0f0f0),
            page_secondary: Color::rgb(0x909090),
            page_tertiary: Color::rgb(0x555555),
        },
        surface: ThemeColorSurface {
            page: Color::rgb(0x0c0c0c),
            card: Color::rgb(0x0c0c0c),
            sidebar: Color::rgb(0x121212),
            popover: Color::rgb(0x161616),
            float: Color::rgb(0x101010),
            secondary: Color::rgb(0x141414),
            accent: Color::rgb(0x1f1f1f),
            hover: Color::rgb(0x202020),
            active: Color::rgb(0x2a2a2a),
            code: Color::rgb(0x0e0e0e),
        },
        border: ThemeColorBorder {
            subtle: Color::rgb(0x1f1f1f),
            strong: Color::rgb(0x2a2a2a),
            control: Color::rgb(0x1f1f1f),
            sidebar: Color::rgb(0x1f1f1f),
            focus: Color::rgb(0x404040),
        },
        button: ThemeColorButton {
            primary: Color::rgb(0xebebeb),
            on_primary: Color::rgb(0x0a0a0a),
            onboarding: Color::rgb(0xffffff),
            on_onboarding: Color::rgb(0x0a0a0a),
        },
        error: ThemeColorError {
            text: Color::rgb(0xf87171),
            surface: Color::rgba(0xf87171, 0.1),
        },
        status: ThemeColorStatus {
            running: Color::rgb(0x4ade80),
            waiting: Color::rgb(0xfb923c),
            failed: Color::rgb(0xf87171),
        },
        merge: ThemeColorMerge {
            normal: Color::rgb(0xc4b5fd),
            hover: Color::rgb(0xddd6fe),
        },
        official: Color::rgb(0x4ade80),
        brand: Color::rgb(0x6f8fe8),
        tint: Color::rgb(0x6f8fe8),
        selection: ThemeColorSelection {
            normal: Color::rgba(0x6f8fe8, 0.22),
            soft: Color::rgba(0x6f8fe8, 0.14),
        },
        glow: Color::rgba(0x6f8fe8, 0.11),
        ink: Color::rgb(0xffffff),
        fleet: ThemeColorFleet {
            card: Color::rgb(0x151515),
            card_line: Color::rgba(0xffffff, 0.07),
        },
        files: ThemeColorFiles {
            modified: Color::rgb(0xe0b367),
            new: Color::rgb(0x73c991),
        },
        terminal: ThemeColorTerminal {
            text: Color::rgb(0xe4e4e4),
            caret: Color::rgb(0x4f8ff7),
        },
    },
    shadow: ThemeShadow {
        menu: &[crate::Shadow { color: Color::rgba(0x000000, 0.42), x: 0.0, y: -8.0, blur: 28.0, spread: 0.0, inset: false }],
        dialog: &[crate::Shadow { color: Color::rgba(0x000000, 0.4), x: 0.0, y: 20.0, blur: 60.0, spread: 0.0, inset: false }],
        confirm: &[crate::Shadow { color: Color::rgba(0x000000, 0.45), x: 0.0, y: 20.0, blur: 50.0, spread: 0.0, inset: false }, crate::Shadow { color: Color::rgba(0x000000, 0.25), x: 0.0, y: 4.0, blur: 12.0, spread: 0.0, inset: false }],
        review: &[crate::Shadow { color: Color::rgba(0x000000, 0.5), x: 0.0, y: 18.0, blur: 48.0, spread: 0.0, inset: false }],
        knob: &[crate::Shadow { color: Color::rgba(0x000000, 0.25), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, inset: false }],
        knob_soft: &[crate::Shadow { color: Color::rgba(0x000000, 0.15), x: 0.0, y: 1.0, blur: 2.0, spread: 0.0, inset: false }],
        top_light: &[crate::Shadow { color: Color::rgba(0xffffff, 0.04), x: 0.0, y: 1.0, blur: 0.0, spread: 0.0, inset: true }],
        float_ring: &[crate::Shadow { color: Color::rgba(0xffffff, 0.1), x: 0.0, y: 0.0, blur: 0.0, spread: 1.0, inset: false }],
        fleet_card: &[crate::Shadow { color: Color::rgba(0x000000, 0.8), x: 0.0, y: 10.0, blur: 30.0, spread: -18.0, inset: false }],
    },
};

/// Type. A step of a scale is a value that at least five files of the web UI of 0.4.0 used, named by that value; one that belongs to a single screen comes with the screen.
pub mod typography {
    pub mod family {
        /// Geist ships with the app; the rest is what stands in for it. CSS: `--font-sans`.
        pub const SANS: &[&str] = &["Geist Variable", "-apple-system", "BlinkMacSystemFont", "sans-serif"];
        /// The system's own monospace where it has one: the app ships none. CSS: `--font-mono`.
        pub const MONO: &[&str] = &["SF Mono", "Geist Mono", "ui-monospace", "Menlo", "monospace"];
    }

    pub mod body {
        /// Text that is given no size of its own.
        pub const SIZE: f32 = 13.0;
        pub const LEADING: f32 = 1.5;
    }

    pub mod size {
        pub const S9: f32 = 9.0;
        pub const S9_5: f32 = 9.5;
        pub const S10: f32 = 10.0;
        pub const S10_5: f32 = 10.5;
        pub const S11: f32 = 11.0;
        pub const S11_5: f32 = 11.5;
        pub const S12: f32 = 12.0;
        pub const S12_5: f32 = 12.5;
        pub const S13: f32 = 13.0;
        pub const S13_5: f32 = 13.5;
        pub const S14: f32 = 14.0;
        pub const S15: f32 = 15.0;
        pub const S16: f32 = 16.0;
        pub const S18: f32 = 18.0;
    }

    pub mod weight {
        pub const REGULAR: u16 = 400;
        pub const MEDIUM: u16 = 500;
        pub const SEMIBOLD: u16 = 600;
        pub const BOLD: u16 = 700;
    }

    /// Line height, as a multiple of the size. Named in hundredths.
    pub mod leading {
        pub const L100: f32 = 1.0;
        pub const L120: f32 = 1.2;
        pub const L130: f32 = 1.3;
        pub const L135: f32 = 1.35;
        pub const L140: f32 = 1.4;
        pub const L145: f32 = 1.45;
        pub const L150: f32 = 1.5;
        pub const L155: f32 = 1.55;
        pub const L160: f32 = 1.6;
        pub const L165: f32 = 1.65;
        pub const L170: f32 = 1.7;
    }

    /// Letter-spacing as a part of the size (CSS `em`). Named in thousandths.
    pub mod tracking {
        pub const MINUS_25: f32 = -0.025;
        pub const MINUS_10: f32 = -0.01;
        pub const MINUS_5: f32 = -0.005;
        pub const PLUS_20: f32 = 0.02;
        pub const PLUS_40: f32 = 0.04;
        pub const PLUS_60: f32 = 0.06;
        pub const PLUS_80: f32 = 0.08;
        pub const PLUS_100: f32 = 0.1;
        pub const PLUS_120: f32 = 0.12;
    }

    /// Letter-spacing that doesn't grow with the size.
    pub mod tracking_px {
        pub const T0_3: f32 = 0.3;
        pub const T0_4: f32 = 0.4;
        pub const T0_5: f32 = 0.5;
        pub const T0_6: f32 = 0.6;
    }

    /// The chat's three styles. Every size here is multiplied by the user's text size for the chat.
    pub mod chat {
        pub mod clean {
            /// CSS: `--chat-col`.
            pub const COLUMN: f32 = 780.0;
            /// CSS: `--md-size`.
            pub const SIZE: f32 = 15.0;
            /// CSS: `--md-lh`.
            pub const LEADING: f32 = 1.7;
            /// CSS: `--md-gap`.
            pub const GAP: f32 = 16.0;
            /// CSS: `--md-h1`.
            pub const H1: f32 = 20.0;
            /// CSS: `--md-h2`.
            pub const H2: f32 = 17.0;
            /// CSS: `--md-h3`.
            pub const H3: f32 = 15.0;
            /// CSS: `--um-size`.
            pub const OWN_SIZE: f32 = 14.5;
        }

        pub mod reading {
            /// CSS: `--chat-col`.
            pub const COLUMN: f32 = 700.0;
            /// CSS: `--md-size`.
            pub const SIZE: f32 = 16.5;
            /// CSS: `--md-lh`.
            pub const LEADING: f32 = 1.72;
            /// CSS: `--md-gap`.
            pub const GAP: f32 = 18.0;
            /// CSS: `--md-h1`.
            pub const H1: f32 = 23.0;
            /// CSS: `--md-h2`.
            pub const H2: f32 = 19.5;
            /// CSS: `--md-h3`.
            pub const H3: f32 = 17.0;
            /// CSS: `--um-size`.
            pub const OWN_SIZE: f32 = 15.0;
            /// CSS: `--md-font`.
            pub const FAMILY: &[&str] = &["Tiempos Text", "Iowan Old Style", "Charter", "Source Serif 4", "Georgia", "serif"];
        }

        pub mod focused {
            /// CSS: `--chat-col`.
            pub const COLUMN: f32 = 760.0;
            /// CSS: `--md-size`.
            pub const SIZE: f32 = 15.0;
            /// CSS: `--md-lh`.
            pub const LEADING: f32 = 1.7;
            /// CSS: `--md-gap`.
            pub const GAP: f32 = 16.0;
            /// CSS: `--md-h1`.
            pub const H1: f32 = 20.0;
            /// CSS: `--md-h2`.
            pub const H2: f32 = 17.0;
            /// CSS: `--md-h3`.
            pub const H3: f32 = 15.0;
            /// CSS: `--um-size`.
            pub const OWN_SIZE: f32 = 14.5;
        }
    }

    /// The user's own message in the chat.
    pub mod message {
        pub const PADDING_Y: f32 = 10.0;
        pub const PADDING_X: f32 = 15.0;
        /// CSS: `--um-radius`.
        pub const RADIUS: f32 = 18.0;
        /// CSS: `--um-gap`.
        pub const GAP: f32 = 28.0;
        /// CSS: `--um-lh`.
        pub const LEADING: f32 = 1.6;
        /// A part of the column's width. CSS: `--um-max`.
        pub const MAX_WIDTH: f32 = 0.82;
    }
}

/// Gaps, padding and margins, in the steps at least twenty files of the web UI of 0.4.0 used.
pub mod space {
    pub const S1: f32 = 1.0;
    pub const S2: f32 = 2.0;
    pub const S3: f32 = 3.0;
    pub const S4: f32 = 4.0;
    pub const S5: f32 = 5.0;
    pub const S6: f32 = 6.0;
    pub const S7: f32 = 7.0;
    pub const S8: f32 = 8.0;
    pub const S9: f32 = 9.0;
    pub const S10: f32 = 10.0;
    pub const S11: f32 = 11.0;
    pub const S12: f32 = 12.0;
    pub const S13: f32 = 13.0;
    pub const S14: f32 = 14.0;
    pub const S16: f32 = 16.0;
    pub const S18: f32 = 18.0;
    pub const S20: f32 = 20.0;
    pub const S22: f32 = 22.0;
    pub const S24: f32 = 24.0;
}

/// Corners, in the steps at least five files of the web UI of 0.4.0 used. A circle is half its own size, so it needs no step.
pub mod radius {
    pub const R1: f32 = 1.0;
    pub const R2: f32 = 2.0;
    pub const R3: f32 = 3.0;
    pub const R4: f32 = 4.0;
    pub const R5: f32 = 5.0;
    pub const R6: f32 = 6.0;
    pub const R7: f32 = 7.0;
    pub const R8: f32 = 8.0;
    pub const R9: f32 = 9.0;
    pub const R10: f32 = 10.0;
    pub const R12: f32 = 12.0;
    pub const R14: f32 = 14.0;
    /// Ends that are always round.
    pub const PILL: f32 = 999.0;
}

/// Motion. The policy for when anything moves is `MotionLevel` in src/lib.rs.
pub mod motion {
    /// The steps at least five files of the web UI of 0.4.0 used. Most are a hover or a press; from 1000 on they are loops.
    pub mod duration {
        pub const MS80: std::time::Duration = std::time::Duration::from_millis(80);
        pub const MS100: std::time::Duration = std::time::Duration::from_millis(100);
        pub const MS120: std::time::Duration = std::time::Duration::from_millis(120);
        pub const MS140: std::time::Duration = std::time::Duration::from_millis(140);
        pub const MS150: std::time::Duration = std::time::Duration::from_millis(150);
        pub const MS160: std::time::Duration = std::time::Duration::from_millis(160);
        pub const MS180: std::time::Duration = std::time::Duration::from_millis(180);
        pub const MS200: std::time::Duration = std::time::Duration::from_millis(200);
        pub const MS220: std::time::Duration = std::time::Duration::from_millis(220);
        pub const MS250: std::time::Duration = std::time::Duration::from_millis(250);
        pub const MS260: std::time::Duration = std::time::Duration::from_millis(260);
        pub const MS300: std::time::Duration = std::time::Duration::from_millis(300);
        pub const MS1000: std::time::Duration = std::time::Duration::from_millis(1000);
        pub const MS1200: std::time::Duration = std::time::Duration::from_millis(1200);
        pub const MS1400: std::time::Duration = std::time::Duration::from_millis(1400);
    }

    pub mod easing {
        /// CSS `ease`: hovers and colour changes.
        pub const EASE: crate::CubicBezier = crate::CubicBezier { x1: 0.25, y1: 0.1, x2: 0.25, y2: 1.0 };
        /// CSS `ease-in`.
        pub const EASE_IN: crate::CubicBezier = crate::CubicBezier { x1: 0.42, y1: 0.0, x2: 1.0, y2: 1.0 };
        /// CSS `ease-out`.
        pub const EASE_OUT: crate::CubicBezier = crate::CubicBezier { x1: 0.0, y1: 0.0, x2: 0.58, y2: 1.0 };
        /// CSS `ease-in-out`: what breathes in a loop.
        pub const EASE_IN_OUT: crate::CubicBezier = crate::CubicBezier { x1: 0.42, y1: 0.0, x2: 0.58, y2: 1.0 };
        /// Panels, sheets and what unfolds: quick away, long to rest.
        pub const GLIDE: crate::CubicBezier = crate::CubicBezier { x1: 0.32, y1: 0.72, x2: 0.0, y2: 1.0 };
        /// The Fleet map's cards, and menus.
        pub const SETTLE: crate::CubicBezier = crate::CubicBezier { x1: 0.2, y1: 0.7, x2: 0.2, y2: 1.0 };
        /// The Fleet island, and panels that slide in.
        pub const SNAP: crate::CubicBezier = crate::CubicBezier { x1: 0.2, y1: 0.8, x2: 0.2, y2: 1.0 };
        /// What comes in and stops softly.
        pub const ARRIVE: crate::CubicBezier = crate::CubicBezier { x1: 0.22, y1: 1.0, x2: 0.36, y2: 1.0 };
        /// What moves from one place on the screen to another.
        pub const STANDARD: crate::CubicBezier = crate::CubicBezier { x1: 0.4, y1: 0.0, x2: 0.2, y2: 1.0 };
        /// The opening of the app.
        pub const EMPHASIZED: crate::CubicBezier = crate::CubicBezier { x1: 0.2, y1: 0.0, x2: 0.0, y2: 1.0 };
        /// What goes away.
        pub const LEAVE: crate::CubicBezier = crate::CubicBezier { x1: 0.4, y1: 0.0, x2: 1.0, y2: 1.0 };
    }

    /// The Fleet map.
    pub mod fleet {
        /// The spring that carries a card to its place, for a mass of 1.
        pub const SPRING_STIFFNESS: f32 = 220.0;
        /// Twice the root of the stiffness: no bounce.
        pub const SPRING_DAMPING: f32 = 29.6648;
        /// A card that comes in.
        pub const APPEAR: std::time::Duration = std::time::Duration::from_millis(480);
        /// A new step's light, from its card to the hub.
        pub const SPARK: std::time::Duration = std::time::Duration::from_millis(1100);
    }
}

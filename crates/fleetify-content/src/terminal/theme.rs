//! A terminal's colours: calm tones with a blue cursor. The ground is the
//! surface that the terminal is on.

use std::time::Duration;

use super::Colors;

/// The cursor goes away and comes back in this time.
const BLINKS: Duration = Duration::from_millis(1200);

/// The colours in the light theme, or in the dark one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub text: u32,
    pub cursor: u32,
    /// The letter under the cursor.
    pub on_cursor: u32,
    /// What lies over selected letters, and how strong it is, in percent.
    pub selection: u32,
    pub selection_strength: u8,
    /// Black, red, green, yellow, blue, magenta, cyan and white, then the same
    /// brighter.
    pub own: [u32; 16],
}

pub const LIGHT: Theme = Theme {
    text: 0x1f_23_28,
    cursor: 0x1f_6f_eb,
    on_cursor: 0xff_ff_ff,
    selection: 0x1f_6f_eb,
    selection_strength: 18,
    own: [
        0x24_29_2f, 0xcf_22_2e, 0x1a_7f_37, 0x9a_67_00, 0x09_69_da, 0x82_50_df, 0x1b_7c_83,
        0x6e_77_81, 0x57_60_6a, 0xa4_0e_26, 0x11_63_29, 0x7d_4e_00, 0x21_8b_ff, 0xa4_75_f9,
        0x31_92_aa, 0x8c_95_9f,
    ],
};

pub const DARK: Theme = Theme {
    text: 0xe4_e4_e4,
    cursor: 0x4f_8f_f7,
    on_cursor: 0xff_ff_ff,
    selection: 0x5a_96_ff,
    selection_strength: 28,
    own: [
        0x2e_2e_2e, 0xf4_7c_7c, 0x8f_cf_62, 0xe6_c0_6a, 0x5e_a2_ff, 0xc4_9b_ff, 0x5c_cf_e0,
        0xd4_d4_d4, 0x6b_6b_6b, 0xff_9a_9a, 0xa9_e0_7f, 0xf2_d4_8a, 0x86_ba_ff, 0xd6_b8_ff,
        0x86_e1_ee, 0xff_ff_ff,
    ],
};

impl Theme {
    pub fn of(is_dark: bool) -> Self {
        if is_dark {
            DARK
        } else {
            LIGHT
        }
    }

    /// What a program is told that asks for them, on the ground `ground`.
    pub fn colors(&self, ground: u32) -> Colors {
        let mut colors = [0; 19];
        colors[..16].copy_from_slice(&self.own);
        colors[16..].copy_from_slice(&[self.text, ground, self.cursor]);
        colors
    }
}

/// How much of the cursor shows, this long after something last changed.
pub fn caret(since: Duration) -> f32 {
    let part = (since.as_secs_f32() / BLINKS.as_secs_f32()).fract();
    let ease = |part: f32| part * part * (3.0 - 2.0 * part);
    match part {
        ..0.48 => 1.0,
        ..0.68 => 1.0 - ease((part - 0.48) / 0.2),
        ..0.88 => 0.0,
        _ => ease((part - 0.88) / 0.12),
    }
}

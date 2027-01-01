//! The mark that is the icon.

/// The mark in white and in dark, at 32 px (assets/icons/README.md). Windows draws it
/// at 16 to 24 px on most screens, and scales it down itself.
const LIGHT: &[u8] = include_bytes!("../../../../../assets/icons/tray-mark-light.png");
const DARK: &[u8] = include_bytes!("../../../../../assets/icons/tray-mark-dark.png");
/// How wide and how high a mark is.
pub const SIZE: i32 = 32;

/// The mark that can be seen on the taskbar: the dark one on a light taskbar, and else
/// the white one. `uses_light_theme` is what Windows keeps as `SystemUsesLightTheme`,
/// where any value but 0 is on. Windows 10 before 1903 has no light taskbar, and no
/// such value.
pub fn mark(uses_light_theme: Option<u32>) -> &'static [u8] {
    match uses_light_theme {
        None | Some(0) => LIGHT,
        Some(_) => DARK,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which mark `png` is, for readable failures.
    fn name(png: &[u8]) -> &'static str {
        if png == DARK {
            "dark"
        } else if png == LIGHT {
            "white"
        } else {
            "neither"
        }
    }

    #[test]
    fn a_light_taskbar_gets_the_dark_mark() {
        assert_eq!(name(mark(Some(1))), "dark");
    }

    #[test]
    fn a_dark_taskbar_gets_the_white_mark() {
        assert_eq!(name(mark(Some(0))), "white");
    }

    #[test]
    fn without_the_value_the_taskbar_is_dark() {
        assert_eq!(name(mark(None)), "white");
    }

    #[test]
    fn any_value_but_zero_counts_as_on_as_for_any_windows_switch() {
        assert_eq!(name(mark(Some(2))), "dark");
        assert_eq!(name(mark(Some(u32::MAX))), "dark");
    }

    #[test]
    fn each_mark_has_its_size_and_its_colour() {
        // So that neither was swapped for the other.
        for (png, name, colour) in [(LIGHT, "white", 255u8), (DARK, "dark", 10u8)] {
            let image = image::load_from_memory(png).expect("a PNG").to_rgba8();
            assert_eq!(
                image.dimensions(),
                (SIZE as u32, SIZE as u32),
                "the {name} mark"
            );
            let solid: Vec<_> = image.pixels().filter(|pixel| pixel[3] == 255).collect();
            assert!(solid.len() > 50, "the {name} mark has no solid bars");
            for pixel in solid {
                for channel in &pixel.0[..3] {
                    assert!(
                        channel.abs_diff(colour) <= 8,
                        "the {name} mark has a pixel {pixel:?}"
                    );
                }
            }
        }
    }
}

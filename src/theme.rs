use serde::{Deserialize, Serialize};
use slint::Color;

use crate::Palette;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Theme {
    #[default]
    Graphite,
    Glass,
    Ivory,
}

impl Theme {
    pub(crate) fn from_index(index: i32) -> Self {
        match index {
            1 => Self::Glass,
            2 => Self::Ivory,
            _ => Self::Graphite,
        }
    }

    pub(crate) fn index(self) -> i32 {
        self as i32
    }

    pub(crate) fn palette(self, wallpaper: Sample) -> Palette {
        match self {
            Self::Graphite => Palette {
                panel: hex(0x1c1e29),
                sidebar: hex(0x171924),
                control: hex(0x252737),
                hover: hex(0x2d2f43),
                ink: hex(0xf4f3ff),
                muted: hex(0xb0afc3),
                accent: hex(0xc8b9ff),
                selection: hex(0x33304e),
                primary: hex(0x754dcb),
                shadow: Color::from_argb_u8(116, 11, 12, 24),
                error: hex(0xffc2c9),
            },
            Self::Glass => Palette {
                panel: rgb(
                    mix(
                        [40, 46, 70],
                        wallpaper.accent,
                        if wallpaper.dark { 9 } else { 6 },
                    ),
                    245,
                ),
                sidebar: Color::from_argb_u8(196, 26, 32, 54),
                control: Color::from_argb_u8(162, 46, 54, 82),
                hover: Color::from_argb_u8(204, 58, 69, 104),
                ink: hex(0xf5f6ff),
                muted: hex(0xcdd4ec),
                accent: hex(0xc0d7ff),
                selection: hex(0x354d72),
                primary: hex(0x5a62b7),
                shadow: Color::from_argb_u8(100, 11, 12, 24),
                error: hex(0xffc8cc),
            },
            Self::Ivory => Palette {
                panel: hex(0xfffaf2),
                sidebar: hex(0xf6efe7),
                control: hex(0xece4de),
                hover: hex(0xe1d7cf),
                ink: hex(0x2b2330),
                muted: hex(0x665b69),
                accent: hex(0x624197),
                selection: hex(0xeadff6),
                primary: hex(0x7047ad),
                shadow: Color::from_argb_u8(88, 40, 28, 33),
                error: hex(0x8f263c),
            },
        }
    }
}

fn hex(color: u32) -> Color {
    Color::from_rgb_u8((color >> 16) as u8, (color >> 8) as u8, color as u8)
}

fn rgb([red, green, blue]: [u8; 3], opacity: u8) -> Color {
    Color::from_argb_u8(opacity, red, green, blue)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub(crate) accent: [u8; 3],
    pub(crate) dark: bool,
}

impl Default for Sample {
    fn default() -> Self {
        Self {
            accent: [76, 130, 193],
            dark: false,
        }
    }
}

impl Sample {
    pub(crate) fn from_pixels(pixels: impl IntoIterator<Item = [u8; 3]>) -> Self {
        let mut totals = [0_u64; 3];
        let mut weighted = [0_u64; 3];
        let mut sum = 0;
        let mut count = 0;
        for [red, green, blue] in pixels {
            let pixel = [red, green, blue];
            let span = u64::from(*pixel.iter().max().unwrap() - *pixel.iter().min().unwrap());
            let weight = span * span;
            for (index, channel) in pixel.into_iter().enumerate() {
                totals[index] += u64::from(channel);
                weighted[index] += u64::from(channel) * weight;
            }
            sum += weight;
            count += 1;
        }
        if count == 0 {
            return Self::default();
        }
        let average = totals.map(|channel| (channel / count) as u8);
        let brightness =
            u32::from(average[0]) * 21 + u32::from(average[1]) * 72 + u32::from(average[2]) * 7;
        Self {
            accent: if sum / count < 100 {
                mix(average, Self::default().accent, 48)
            } else {
                weighted.map(|channel| (channel / sum) as u8)
            },
            dark: brightness < 110 * 100,
        }
    }
}

fn mix(first: [u8; 3], second: [u8; 3], percent: u16) -> [u8; 3] {
    std::array::from_fn(|index| {
        ((u16::from(first[index]) * (100 - percent) + u16::from(second[index]) * percent) / 100)
            as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_glass_changes_with_the_desktop_wallpaper() {
        let daylight = Sample::from_pixels([[231, 138, 105]; 3]);
        let night = Sample::from_pixels([[24, 32, 89]; 3]);
        assert_ne!(
            Theme::Glass.palette(daylight).panel,
            Theme::Glass.palette(night).panel
        );
        assert_eq!(
            Theme::Graphite.palette(daylight).panel,
            Theme::Graphite.palette(night).panel
        );
        assert_eq!(
            Theme::Ivory.palette(daylight).panel,
            Theme::Ivory.palette(night).panel
        );
    }
}

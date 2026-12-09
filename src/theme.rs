use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};

use crate::GlassColors;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum Theme {
    #[default]
    Auto,
    Blue,
    Lavender,
    Sage,
    Midnight,
    Sunset,
}

impl Theme {
    pub(crate) const ALL: [Self; 6] = [
        Self::Auto,
        Self::Blue,
        Self::Lavender,
        Self::Sage,
        Self::Midnight,
        Self::Sunset,
    ];

    pub(crate) fn index(self) -> i32 {
        self as i32
    }

    fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Blue => "blue",
            Self::Lavender => "lavender",
            Self::Sage => "sage",
            Self::Midnight => "midnight",
            Self::Sunset => "sunset",
        }
    }

    fn parse(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|theme| theme.key() == key.trim())
            .unwrap_or_default()
    }

    pub(crate) fn load(path: Option<&Path>) -> Self {
        path.and_then(|path| fs::read_to_string(path).ok())
            .as_deref()
            .map(Self::parse)
            .unwrap_or_default()
    }

    pub(crate) fn save(self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("tmp");
        fs::write(&temporary, self.key())?;
        fs::rename(temporary, path)
    }

    pub(crate) fn colors(self, wallpaper: Sample) -> GlassColors {
        let (accent, dark) = match self {
            Self::Auto => (wallpaper.accent, wallpaper.dark),
            Self::Blue => ([56, 120, 199], false),
            Self::Lavender => ([116, 73, 181], false),
            Self::Sage => ([56, 112, 80], false),
            Self::Midnight => ([89, 175, 232], true),
            Self::Sunset => return sunset(),
        };
        let glass = mix(
            if dark { [15, 20, 35] } else { [249, 251, 255] },
            accent,
            16,
        );
        let deep = mix(glass, accent, if dark { 9 } else { 13 });
        let ink = if dark { [249, 251, 255] } else { [16, 28, 46] };
        let muted = if dark { [214, 224, 239] } else { [42, 58, 81] };
        let focus = mix(
            if dark { [225, 243, 255] } else { [18, 34, 72] },
            accent,
            36,
        );
        GlassColors {
            glass: alpha(glass, 246),
            deep_glass: alpha(deep, 250),
            light_bloom: alpha(mix(accent, [255, 255, 255], 48), if dark { 25 } else { 57 }),
            color_bloom: alpha(accent, if dark { 56 } else { 43 }),
            highlight: alpha([255, 255, 255], if dark { 66 } else { 145 }),
            shadow: alpha([11, 18, 35], if dark { 82 } else { 58 }),
            ink: alpha(ink, 255),
            muted: alpha(muted, 255),
            focus: alpha(focus, 255),
            line: alpha(mix(muted, accent, 26), 65),
            control: alpha(mix(glass, [255, 255, 255], if dark { 8 } else { 57 }), 228),
            active_control: alpha(mix(glass, [255, 255, 255], if dark { 16 } else { 95 }), 245),
            hover: alpha(accent, if dark { 52 } else { 35 }),
            selection: alpha(accent, if dark { 90 } else { 66 }),
            selected_text_bg: alpha(if dark { [44, 81, 134] } else { [43, 74, 126] }, 255),
            error: alpha(if dark { [255, 201, 199] } else { [126, 27, 35] }, 255),
        }
    }
}

fn sunset() -> GlassColors {
    GlassColors {
        glass: alpha([240, 168, 145], 246),
        deep_glass: alpha([215, 132, 165], 250),
        light_bloom: alpha([255, 209, 131], 165),
        color_bloom: alpha([187, 70, 129], 112),
        highlight: alpha([255, 239, 220], 155),
        shadow: alpha([52, 26, 47], 70),
        ink: alpha([47, 22, 38], 255),
        muted: alpha([74, 34, 55], 255),
        focus: alpha([107, 42, 80], 255),
        line: alpha([101, 48, 79], 65),
        control: alpha([255, 223, 207], 224),
        active_control: alpha([255, 239, 230], 245),
        hover: alpha([255, 224, 197], 110),
        selection: alpha([255, 239, 218], 172),
        selected_text_bg: alpha([108, 43, 80], 255),
        error: alpha([97, 18, 39], 255),
    }
}

pub(crate) fn surface_grain() -> Image {
    const SIZE: u32 = 128;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    let mut noise = 0xc46a_27e5_u32;
    for pixel in buffer.make_mut_slice() {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        let tone = if noise & 0x10 == 0 { 0 } else { 255 };
        *pixel = Rgba8Pixel {
            r: tone,
            g: tone,
            b: tone,
            a: (noise & 0x0f) as u8,
        };
    }
    Image::from_rgba8(buffer)
}

pub(crate) fn settings_path() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|directory| directory.join("DesktopPanel").join("theme.txt"))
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
        let mut total = [0_u64; 3];
        let mut colors = [0_u64; 3];
        let mut weight_sum = 0;
        let mut count = 0;
        for pixel in pixels {
            let span = u64::from(pixel.iter().max().unwrap() - pixel.iter().min().unwrap());
            let weight = span * span;
            for (index, channel) in pixel.into_iter().enumerate() {
                let channel = u64::from(channel);
                total[index] += channel;
                colors[index] += channel * weight;
            }
            weight_sum += weight;
            count += 1;
        }
        if count == 0 {
            return Self::default();
        }
        let average = total.map(|channel| (channel / count) as u8);
        Self {
            accent: if weight_sum / count < 100 {
                mix(average, Self::default().accent, 48)
            } else {
                colors.map(|channel| (channel / weight_sum) as u8)
            },
            dark: luminance(average) < 0.20,
        }
    }
}

fn mix(first: [u8; 3], second: [u8; 3], percent: u32) -> [u8; 3] {
    std::array::from_fn(|index| {
        ((u32::from(first[index]) * (100 - percent) + u32::from(second[index]) * percent) / 100)
            as u8
    })
}

fn luminance(color: [u8; 3]) -> f64 {
    let [red, green, blue] = color.map(|value| {
        let value = f64::from(value) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    red * 0.2126 + green * 0.7152 + blue * 0.0722
}

fn alpha([red, green, blue]: [u8; 3], opacity: u8) -> Color {
    Color::from_argb_u8(opacity, red, green, blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_theme_responds_to_wallpaper_color_and_brightness() {
        let coral = Sample::from_pixels([[234, 135, 110]; 12]);
        let deep_blue = Sample::from_pixels([[17, 42, 104]; 12]);
        assert_eq!(coral.accent, [234, 135, 110]);
        assert!(!coral.dark);
        assert!(deep_blue.dark);
        assert_ne!(
            Theme::Auto.colors(coral).ink,
            Theme::Auto.colors(deep_blue).ink
        );
        assert_eq!(
            Theme::Sage.colors(coral).ink,
            Theme::Sage.colors(deep_blue).ink
        );
    }

    #[test]
    fn themes_round_trip_and_unknown_values_use_automatic() {
        for theme in Theme::ALL {
            assert_eq!(Theme::parse(theme.key()), theme);
        }
        assert_eq!(Theme::parse("unknown-theme"), Theme::Auto);
    }

    #[test]
    fn saturated_theme_has_an_opaque_readable_material() {
        let colors = Theme::Sunset.colors(Sample::default());
        for surface in [colors.glass, colors.deep_glass] {
            assert!(surface.alpha() >= 245);
            let background = luminance([surface.red(), surface.green(), surface.blue()]);
            let foreground = luminance([
                colors.muted.red(),
                colors.muted.green(),
                colors.muted.blue(),
            ]);
            assert!((background + 0.05) / (foreground + 0.05) >= 4.5);
        }
    }
}

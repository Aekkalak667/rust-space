use std::collections::VecDeque;

use slint::{Image, Rgba8Pixel};

pub(crate) fn remove_invalid_shell_border(image: &mut image::RgbaImage) -> bool {
    fn is_dim_neutral([red, green, blue, alpha]: [u8; 4]) -> bool {
        (1..=96).contains(&alpha) && red.max(green).max(blue) - red.min(green).min(blue) <= 12
    }

    fn is_invalid_border(pixel: [u8; 4]) -> bool {
        is_dim_neutral(pixel) && pixel[0] > pixel[3].saturating_add(8)
    }

    let (width, height) = image.dimensions();
    let mut removed = false;
    // A Shell bitmap can carry a pale, low-alpha frame with invalid premultiplied RGB.
    // Require the same pattern along all four sides before erasing a perimeter.
    for inset in 0..(width.min(height).saturating_sub(8) / 2).min(4) {
        let right = width - inset - 1;
        let bottom = height - inset - 1;
        let horizontal_matches = |y| {
            let count = (inset..=right)
                .filter(|&x| is_invalid_border(image.get_pixel(x, y).0))
                .count() as u32;
            count * 4 >= (right - inset + 1) * 3
        };
        let vertical_matches = |x| {
            let count = (inset..=bottom)
                .filter(|&y| is_invalid_border(image.get_pixel(x, y).0))
                .count() as u32;
            count * 4 >= (bottom - inset + 1) * 3
        };
        if !horizontal_matches(inset)
            || !horizontal_matches(bottom)
            || !vertical_matches(inset)
            || !vertical_matches(right)
        {
            break;
        }
        let mut clear = |x, y| {
            let pixel = image.get_pixel_mut(x, y);
            if is_dim_neutral(pixel.0) {
                *pixel = image::Rgba([0; 4]);
            }
        };
        for x in inset..=right {
            clear(x, inset);
            clear(x, bottom);
        }
        for y in inset + 1..bottom {
            clear(inset, y);
            clear(right, y);
        }
        removed = true;
    }
    removed
}

pub(crate) fn normalize_premultiplied_alpha(image: &mut image::RgbaImage) {
    for pixel in image.pixels_mut() {
        let [red, green, blue, alpha] = pixel.0;
        let peak = red.max(green).max(blue);
        if peak > alpha {
            for channel in &mut pixel.0[..3] {
                *channel = (u16::from(*channel) * u16::from(alpha) / u16::from(peak)) as u8;
            }
        }
    }
}

pub(crate) fn reduce_white_plate(original: &Image) -> Option<Image> {
    let mut image = original.to_rgba8_premultiplied()?;
    let width = image.width() as usize;
    let height = image.height() as usize;
    if width < 8 || height < 8 {
        return None;
    }

    let pixels = image.make_mut_slice();
    let is_white = |pixel: &Rgba8Pixel| {
        pixel.a >= 216
            && pixel.r >= 216
            && pixel.g >= 216
            && pixel.b >= 216
            && pixel.r.abs_diff(pixel.g) <= 16
            && pixel.g.abs_diff(pixel.b) <= 16
    };
    let edges = [
        (0..width).collect::<Vec<_>>(),
        ((height - 1) * width..height * width).collect(),
        (0..height).map(|row| row * width).collect(),
        (0..height).map(|row| row * width + width - 1).collect(),
    ];
    if edges.iter().any(|edge| {
        edge.iter()
            .filter(|&&index| is_white(&pixels[index]))
            .count()
            * 4
            < edge.len() * 3
    }) {
        return None;
    }
    if pixels
        .iter()
        .filter(|pixel| pixel.a >= 170 && !is_white(pixel))
        .count()
        * 20
        < pixels.len()
    {
        return None;
    }
    let mut pending = VecDeque::from_iter(edges.into_iter().flatten());
    while let Some(index) = pending.pop_front() {
        if !is_white(&pixels[index]) {
            continue;
        }
        pixels[index] = Rgba8Pixel::new(0, 0, 0, 0);
        let x = index % width;
        let y = index / width;
        if x > 0 {
            pending.push_back(index - 1);
        }
        if x + 1 < width {
            pending.push_back(index + 1);
        }
        if y > 0 {
            pending.push_back(index - width);
        }
        if y + 1 < height {
            pending.push_back(index + width);
        }
    }
    Some(Image::from_rgba8_premultiplied(image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::SharedPixelBuffer;

    #[test]
    fn strips_a_malformed_shell_frame_and_keeps_the_artwork() {
        let mut icon = image::RgbaImage::new(32, 32);
        let white_mark = image::Rgba([255, 255, 255, 255]);
        for (x, y, pixel) in icon.enumerate_pixels_mut() {
            let inset = x.min(y).min(31 - x).min(31 - y);
            *pixel = match inset {
                0 => image::Rgba([100, 100, 100, 48]),
                1 => image::Rgba([255, 255, 255, 36]),
                12 => white_mark,
                _ => image::Rgba([0; 4]),
            };
        }
        icon.put_pixel(0, 0, image::Rgba([0, 0, 0, 15]));
        assert!(remove_invalid_shell_border(&mut icon));
        assert_eq!(icon.get_pixel(0, 0).0, [0; 4]);
        assert_eq!(icon.get_pixel(1, 16).0, [0; 4]);
        assert_eq!(icon.get_pixel(12, 16), &white_mark);
        assert!(!remove_invalid_shell_border(&mut icon));
    }

    #[test]
    fn leaves_valid_translucent_frames_and_repairs_invalid_alpha() {
        let legitimate = image::Rgba([54, 54, 54, 54]);
        let mut icon = image::RgbaImage::from_pixel(32, 32, legitimate);
        icon.put_pixel(12, 12, image::Rgba([10, 50, 20, 0]));
        icon.put_pixel(13, 12, image::Rgba([200, 100, 50, 100]));
        assert!(!remove_invalid_shell_border(&mut icon));
        normalize_premultiplied_alpha(&mut icon);
        assert_eq!(icon.get_pixel(0, 0), &legitimate);
        assert_eq!(icon.get_pixel(12, 12).0, [0; 4]);
        assert_eq!(icon.get_pixel(13, 12).0, [100, 50, 25, 100]);
    }

    #[test]
    fn removes_a_white_plate_but_preserves_white_inside_the_mark() {
        let white = Rgba8Pixel::new(255, 255, 255, 255);
        let blue = Rgba8Pixel::new(36, 68, 172, 255);
        let mut original = SharedPixelBuffer::new(12, 12);
        original.make_mut_slice().fill(white);
        for y in 3..9 {
            for x in 3..9 {
                original.make_mut_slice()[y * 12 + x] = blue;
            }
        }
        original.make_mut_slice()[65] = white;
        let adjusted =
            reduce_white_plate(&Image::from_rgba8_premultiplied(original.clone())).unwrap();
        let adjusted = adjusted.to_rgba8_premultiplied().unwrap();
        assert_eq!(adjusted.as_slice()[0].a, 0);
        assert_eq!(adjusted.as_slice()[65], white);
        assert_eq!(adjusted.as_slice()[67], blue);
        original.make_mut_slice().fill(Rgba8Pixel::new(0, 0, 0, 0));
        original.make_mut_slice()[65] = white;
        assert!(reduce_white_plate(&Image::from_rgba8_premultiplied(original)).is_none());
    }
}

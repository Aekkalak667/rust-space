use std::collections::VecDeque;

use slint::Image;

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

fn is_white_rgba(pixel: &[u8]) -> bool {
    let [red, green, blue, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
    alpha >= 216
        && red >= 216
        && green >= 216
        && blue >= 216
        && red.abs_diff(green) <= 16
        && green.abs_diff(blue) <= 16
}

fn has_reducible_white_plate(rgba: &[u8], width: usize, height: usize) -> bool {
    if width < 8 || height < 8 {
        return false;
    }
    let Some(expected_len) = width.checked_mul(height).and_then(|n| n.checked_mul(4)) else {
        return false;
    };
    if rgba.len() != expected_len {
        return false;
    }

    let pixel_is_white = |index: usize| {
        let offset = index * 4;
        is_white_rgba(&rgba[offset..offset + 4])
    };
    let bottom_start = (height - 1) * width;
    let top_white = (0..width).filter(|&x| pixel_is_white(x)).count();
    let bottom_white = (0..width)
        .filter(|&x| pixel_is_white(bottom_start + x))
        .count();
    let left_white = (0..height).filter(|&y| pixel_is_white(y * width)).count();
    let right_white = (0..height)
        .filter(|&y| pixel_is_white(y * width + width - 1))
        .count();
    if top_white * 4 < width * 3
        || bottom_white * 4 < width * 3
        || left_white * 4 < height * 3
        || right_white * 4 < height * 3
    {
        return false;
    }

    let total_pixels = width * height;
    let non_white_artwork = rgba
        .chunks_exact(4)
        .filter(|pixel| pixel[3] >= 170 && !is_white_rgba(pixel))
        .count();
    non_white_artwork * 20 >= total_pixels
}

fn flood_clear_white_plate(rgba: &mut [u8], width: usize, height: usize) {
    let mut pending = VecDeque::with_capacity(2 * (width + height));
    let enqueue_if_white = |rgba: &mut [u8], pending: &mut VecDeque<usize>, index: usize| {
        let offset = index * 4;
        if is_white_rgba(&rgba[offset..offset + 4]) {
            rgba[offset..offset + 4].fill(0);
            pending.push_back(index);
        }
    };

    let bottom_start = (height - 1) * width;
    for x in 0..width {
        enqueue_if_white(rgba, &mut pending, x);
        enqueue_if_white(rgba, &mut pending, bottom_start + x);
    }
    for y in 1..height - 1 {
        let row = y * width;
        enqueue_if_white(rgba, &mut pending, row);
        enqueue_if_white(rgba, &mut pending, row + width - 1);
    }

    while let Some(index) = pending.pop_front() {
        let x = index % width;
        let y = index / width;
        if x > 0 {
            enqueue_if_white(rgba, &mut pending, index - 1);
        }
        if x + 1 < width {
            enqueue_if_white(rgba, &mut pending, index + 1);
        }
        if y > 0 {
            enqueue_if_white(rgba, &mut pending, index - width);
        }
        if y + 1 < height {
            enqueue_if_white(rgba, &mut pending, index + width);
        }
    }
}

pub(crate) fn reduce_white_plate_rgba(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let width = width as usize;
    let height = height as usize;
    if !has_reducible_white_plate(rgba, width, height) {
        return None;
    }
    let mut reduced = rgba.to_vec();
    flood_clear_white_plate(&mut reduced, width, height);
    Some(reduced)
}

pub(crate) fn reduce_white_plate(original: &Image) -> Option<Image> {
    let mut image = original.to_rgba8_premultiplied()?;
    let width = image.width() as usize;
    let height = image.height() as usize;
    if !has_reducible_white_plate(image.as_bytes(), width, height) {
        return None;
    }
    flood_clear_white_plate(image.make_mut_bytes(), width, height);
    Some(Image::from_rgba8_premultiplied(image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::{Rgba8Pixel, SharedPixelBuffer};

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

    #[test]
    fn reduce_white_plate_rgba_matches_image_output_and_validates_inputs() {
        let white = [255u8, 255, 255, 255];
        let blue = [36u8, 68, 172, 255];
        let mut raw = Vec::with_capacity(12 * 12 * 4);
        for y in 0..12 {
            for x in 0..12 {
                let pixel = if (3..9).contains(&x) && (3..9).contains(&y) {
                    if x == 5 && y == 5 { white } else { blue }
                } else {
                    white
                };
                raw.extend_from_slice(&pixel);
            }
        }

        let reduced = reduce_white_plate_rgba(&raw, 12, 12).expect("white plate reduced");
        let via_image = reduce_white_plate(&Image::from_rgba8_premultiplied(SharedPixelBuffer::<
            Rgba8Pixel,
        >::clone_from_slice(
            &raw, 12, 12
        )))
        .expect("image white plate reduced")
        .to_rgba8_premultiplied()
        .unwrap();

        assert_eq!(reduced.as_slice(), via_image.as_bytes());
        assert_eq!(&reduced[0..4], &[0, 0, 0, 0]);
        let inner_white = (5 * 12 + 5) * 4;
        assert_eq!(&reduced[inner_white..inner_white + 4], &white);
        let mark_pixel = (5 * 12 + 7) * 4;
        assert_eq!(&reduced[mark_pixel..mark_pixel + 4], &blue);

        // Rejects too-small icons, mismatched slice lengths, and all-white icons.
        assert!(reduce_white_plate_rgba(&raw[..7 * 7 * 4], 7, 7).is_none());
        assert!(reduce_white_plate_rgba(&raw[..100], 12, 12).is_none());
        let all_white = vec![255u8; 12 * 12 * 4];
        assert!(reduce_white_plate_rgba(&all_white, 12, 12).is_none());
    }
}

use std::collections::VecDeque;

use slint::{Image, Rgba8Pixel};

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

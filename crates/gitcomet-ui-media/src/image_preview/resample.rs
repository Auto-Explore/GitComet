use super::{filter::Sampling, source::Decoded};
use fast_image_resize::images::{TypedImage, TypedImageRef};
use fast_image_resize::pixels::F32x4;
use fast_image_resize::{ResizeOptions, Resizer};

pub(super) const TILE: u32 = 512;

/// Global output coordinates give adjacent tiles the same sample phase.
pub(super) fn raster_region(
    source: &image::RgbaImage,
    output: (u32, u32),
    region: (u32, u32, u32, u32),
    sampling: Sampling,
) -> Result<image::RgbaImage, String> {
    let (x, y, w, h) = region;
    let (sw, sh) = source.dimensions();
    if output.0 == 0
        || output.1 == 0
        || w == 0
        || h == 0
        || x.checked_add(w).is_none_or(|end| end > output.0)
        || y.checked_add(h).is_none_or(|end| end > output.1)
    {
        return Err("Invalid image tile dimensions".into());
    }
    if output == source.dimensions() {
        return Ok(image::imageops::crop_imm(source, x, y, w, h).to_image());
    }
    let dx = f64::from(sw) / f64::from(output.0);
    let dy = f64::from(sh) / f64::from(output.1);
    if sampling == Sampling::Nearest {
        return Ok(image::RgbaImage::from_fn(w, h, |i, j| {
            *source.get_pixel(
                (((f64::from(x + i) + 0.5) * dx) as u32).min(sw - 1),
                (((f64::from(y + j) + 0.5) * dy) as u32).min(sh - 1),
            )
        }));
    }
    let halo_x = sampling.support() * dx.max(1.0) + 2.0;
    let halo_y = sampling.support() * dy.max(1.0) + 2.0;
    let left = (f64::from(x) * dx - halo_x).floor().max(0.0) as u32;
    let top = (f64::from(y) * dy - halo_y).floor().max(0.0) as u32;
    let right = ((f64::from(x + w) * dx + halo_x).ceil() as u32).min(sw);
    let bottom = ((f64::from(y + h) * dy + halo_y).ceil() as u32).min(sh);
    if u64::from(right - left) * u64::from(bottom - top) * 16 > 32 * 1024 * 1024 && w == 1 && h == 1
    {
        // Even one output pixel can cover an enormous source. Accumulate it
        // directly instead of allocating an unbounded floating-point ROI.
        return Ok(image::RgbaImage::from_pixel(
            1,
            1,
            streaming_pixel(source, output, (x, y), sampling),
        ));
    }
    // Split the destination before materializing a large floating-point ROI.
    // Each stripe still includes its complete filter halo.
    if u64::from(right - left) * u64::from(bottom - top) * 16 > 32 * 1024 * 1024 && (w > 1 || h > 1)
    {
        let mut result = image::RgbaImage::new(w, h);
        let horizontal = w >= h;
        let first = if horizontal { w / 2 } else { h / 2 };
        let regions = if horizontal {
            [(x, y, first, h), (x + first, y, w - first, h)]
        } else {
            [(x, y, w, first), (x, y + first, w, h - first)]
        };
        for r in regions {
            let tile = raster_region(source, output, r, sampling)?;
            image::imageops::replace(&mut result, &tile, i64::from(r.0 - x), i64::from(r.1 - y));
        }
        return Ok(result);
    }
    let (roi_width, roi_height) = (right - left, bottom - top);
    let mut float_source = Vec::with_capacity(roi_width as usize * roi_height as usize);
    for j in 0..roi_height {
        for i in 0..roi_width {
            let p = source.get_pixel(left + i, top + j).0;
            let a = f32::from(p[3]) / 255.0;
            float_source.push(F32x4::new([
                f32::from(p[0]) / 255.0 * a,
                f32::from(p[1]) / 255.0 * a,
                f32::from(p[2]) / 255.0 * a,
                a,
            ]));
        }
    }
    // Typed views compile the resizer for this one pixel type; the untyped
    // entry point instantiates it for every pixel type the crate supports.
    let float_source =
        TypedImageRef::new(roi_width, roi_height, &float_source).map_err(|e| e.to_string())?;
    let mut output_float = TypedImage::<F32x4>::new(w, h);
    let crop_x = f64::from(x) * dx - f64::from(left);
    let crop_y = f64::from(y) * dy - f64::from(top);
    // The last fractional tile can exceed the source by a few floating-point
    // ulps. Keep the crop inside the ROI without changing its sample phase.
    let crop_width = (f64::from(w) * dx).min(f64::from(roi_width) - crop_x);
    let crop_height = (f64::from(h) * dy).min(f64::from(roi_height) - crop_y);
    let options = ResizeOptions::new()
        .resize_alg(sampling.algorithm())
        .use_alpha(false)
        .crop(crop_x, crop_y, crop_width, crop_height);
    Resizer::new()
        .resize_typed(&float_source, &mut output_float, Some(&options))
        .map_err(|e| e.to_string())?;
    let output_float = output_float.pixels();
    Ok(image::RgbaImage::from_fn(w, h, |i, j| {
        let p = output_float[j as usize * w as usize + i as usize].0;
        let a = p[3].clamp(0.0, 1.0);
        let channel = |c: f32| {
            if a > 1e-8 {
                (c / p[3] * 255.0).round().clamp(0.0, 255.0) as u8
            } else {
                0
            }
        };
        image::Rgba([
            channel(p[0]),
            channel(p[1]),
            channel(p[2]),
            (a * 255.0).round() as u8,
        ])
    }))
}

fn streaming_pixel(
    source: &image::RgbaImage,
    output: (u32, u32),
    pixel: (u32, u32),
    sampling: Sampling,
) -> image::Rgba<u8> {
    let dx = f64::from(source.width()) / f64::from(output.0);
    let dy = f64::from(source.height()) / f64::from(output.1);
    let center = (
        (f64::from(pixel.0) + 0.5) * dx,
        (f64::from(pixel.1) + 0.5) * dy,
    );
    let left = (center.0 - sampling.support() * dx.max(1.0))
        .floor()
        .max(0.0) as u32;
    let top = (center.1 - sampling.support() * dy.max(1.0))
        .floor()
        .max(0.0) as u32;
    let right = ((center.0 + sampling.support() * dx.max(1.0)).ceil() as u32).min(source.width());
    let bottom = ((center.1 + sampling.support() * dy.max(1.0)).ceil() as u32).min(source.height());
    let mut sum = [0.0; 4];
    let mut weights = 0.0;
    for y in top..bottom {
        let wy = sampling.weight((f64::from(y) + 0.5 - center.1) / dy.max(1.0));
        for x in left..right {
            let weight = wy * sampling.weight((f64::from(x) + 0.5 - center.0) / dx.max(1.0));
            let p = source.get_pixel(x, y).0;
            let a = f64::from(p[3]) / 255.0;
            for channel in 0..3 {
                sum[channel] += weight * a * f64::from(p[channel]);
            }
            sum[3] += weight * a;
            weights += weight;
        }
    }
    let channel = |i: usize| {
        if sum[3] > 1e-8 {
            (sum[i] / sum[3]).round().clamp(0.0, 255.0) as u8
        } else {
            0
        }
    };
    image::Rgba([
        channel(0),
        channel(1),
        channel(2),
        (sum[3] / weights * 255.0).round().clamp(0.0, 255.0) as u8,
    ])
}

pub(super) fn tile(
    source: &Decoded,
    output: (u32, u32),
    column: u32,
    row: u32,
    sampling: Sampling,
) -> Result<image::RgbaImage, String> {
    let x = column * TILE;
    let y = row * TILE;
    let w = TILE.min(output.0.saturating_sub(x));
    let h = TILE.min(output.1.saturating_sub(y));
    let mut pixels = match source {
        Decoded::Raster(image) => raster_region(image, output, (x, y, w, h), sampling)?,
        Decoded::Vector(tree, _) => super::svg::raster_region(tree, output, (x, y, w, h))?,
    };
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    Ok(pixels)
}

/// A grid of two colours behind the transparent parts of an image, for a tile
/// that hides what it covers.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct Backing {
    even: [u8; 3],
    odd: [u8; 3],
    /// The side of a square, in thousandths of a device pixel.
    square: u32,
}

impl Backing {
    pub fn solid(color: gpui::Rgba) -> Self {
        Self::grid(color, color, 1.0)
    }

    /// The squares [`gpui::checkerboard`] draws in `pattern` over `base`.
    pub fn grid(base: gpui::Rgba, pattern: gpui::Rgba, square: f32) -> Self {
        let bgr = |color: gpui::Rgba| {
            [color.b, color.g, color.r].map(|channel| (channel * 255.0).round() as u8)
        };
        Self {
            even: bgr(base),
            odd: bgr(base.blend(pattern)),
            square: (square * 1000.0) as u32,
        }
    }

    pub fn fill(self, tile: &mut image::RgbaImage, column: u32, row: u32) {
        let square = |tile: u32, pixel: u32| {
            (u64::from(tile * TILE + pixel) * 1000 + 500) / u64::from(self.square)
        };
        for (x, y, pixel) in tile.enumerate_pixels_mut() {
            let behind = match (square(column, x) + square(row, y)) % 2 {
                0 => self.even,
                _ => self.odd,
            };
            let alpha = u32::from(pixel.0[3]);
            for (channel, behind) in pixel.0.iter_mut().zip(behind) {
                let blended = u32::from(*channel) * alpha + u32::from(behind) * (255 - alpha);
                *channel = ((blended + 127) / 255) as u8;
            }
            pixel.0[3] = 255;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image_preview::filter::ImageSmoothFilter;

    #[test]
    fn a_backed_tile_is_opaque_and_its_grid_continues_from_tile_to_tile() {
        let source = image::RgbaImage::from_fn(600, 600, |x, _| match x {
            0 => image::Rgba([200, 100, 0, 255]),
            1 => image::Rgba([200, 100, 0, 128]),
            _ => image::Rgba([9, 9, 9, 0]),
        });
        let source = Decoded::Raster(source);
        let backing = Backing::grid(gpui::rgb(0xffffff), gpui::rgba(0x00000080), 10.0);
        let tile = |column, row| {
            let mut pixels = tile(&source, (600, 600), column, row, Sampling::Nearest).unwrap();
            backing.fill(&mut pixels, column, row);
            pixels
        };
        let first = tile(0, 0);
        assert_eq!(first.get_pixel(0, 0).0, [0, 100, 200, 255]);
        assert_eq!(first.get_pixel(1, 0).0, [127, 177, 227, 255]);
        assert_eq!(first.get_pixel(9, 0).0, [255; 4]);
        assert_eq!(first.get_pixel(10, 0).0, [127, 127, 127, 255]);
        assert_eq!(first.get_pixel(10, 10).0, [255; 4]);
        // Pixel 512 of the image, 2 into its 52nd square.
        let second = tile(1, 0);
        assert_eq!(second.get_pixel(0, 0).0, [127, 127, 127, 255]);
        assert_eq!(second.get_pixel(8, 0).0, [255; 4]);
        assert_eq!(tile(1, 1).get_pixel(0, 0).0, [255; 4]);
    }

    #[test]
    fn bounded_memory_accumulation_matches_convolution() {
        let source = image::RgbaImage::from_fn(100, 83, |x, y| {
            image::Rgba([
                (x % 256) as u8,
                (y % 256) as u8,
                128,
                if x % 3 == 0 { 0 } else { 255 },
            ])
        });
        for filter in ImageSmoothFilter::ALL {
            let sampling = Sampling::Smooth(*filter);
            let whole = raster_region(&source, (7, 5), (0, 0, 7, 5), sampling).unwrap();
            for y in 0..5 {
                for x in 0..7 {
                    let streaming = streaming_pixel(&source, (7, 5), (x, y), sampling);
                    for (a, b) in streaming.0.into_iter().zip(whole.get_pixel(x, y).0) {
                        assert!(a.abs_diff(b) <= 1, "{filter:?}: {a} vs {b}");
                    }
                }
            }
        }
    }
    #[test]
    fn nearest_replicates_source_pixels_and_native_size_is_exact() {
        let src = image::RgbaImage::from_fn(2, 2, |x, y| {
            image::Rgba([(x * 127) as u8, (y * 127) as u8, 91, 255])
        });
        let scaled = raster_region(&src, (6, 6), (0, 0, 6, 6), Sampling::Nearest).unwrap();
        for y in 0..6 {
            for x in 0..6 {
                assert_eq!(scaled.get_pixel(x, y), src.get_pixel(x / 3, y / 3));
            }
        }
        for filter in ImageSmoothFilter::ALL {
            assert_eq!(
                raster_region(&src, (2, 2), (0, 0, 2, 2), Sampling::Smooth(*filter)).unwrap(),
                src
            );
        }
    }
    #[test]
    fn tiled_filters_match_whole_image_and_preserve_transparent_edge_color() {
        let src = image::RgbaImage::from_fn(47, 39, |x, y| {
            image::Rgba([255, 40, 0, if (x + y) % 3 == 0 { 0 } else { 255 }])
        });
        for filter in ImageSmoothFilter::ALL {
            for output in [(17, 13), (101, 83)] {
                let sampling = Sampling::Smooth(*filter);
                let whole =
                    raster_region(&src, output, (0, 0, output.0, output.1), sampling).unwrap();
                let part = raster_region(&src, output, (4, 3, 7, 6), sampling).unwrap();
                for y in 0..6 {
                    for x in 0..7 {
                        let p = part.get_pixel(x, y).0;
                        let reference = whole.get_pixel(x + 4, y + 3).0;
                        for c in 0..4 {
                            assert!(
                                p[c].abs_diff(reference[c]) <= 1,
                                "{filter:?}: {p:?} != {reference:?}"
                            );
                        }
                        if p[3] > 0 {
                            assert_eq!(p[0], 255);
                            assert!(p[1].abs_diff(40) <= 1);
                        }
                    }
                }
            }
        }
    }
}

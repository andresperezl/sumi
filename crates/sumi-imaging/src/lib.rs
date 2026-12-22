//! Image utilities used by render.preview, image.stats, image.compare and the MCP server.
//! Field meanings match the image.stats / image.compare result
//! schemas in sumi-spec.

mod css;

use image::imageops::{self, FilterType};
use image::{
    DynamicImage, ImageBuffer, ImageDecoder, ImageError, ImageFormat, ImageReader, Rgba, RgbaImage,
};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use sumi_core::Rect;
use sumi_protocol::{SumiError, SumiResult};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageStats {
    pub width: u32,
    pub height: u32,
    pub mean_luma: f64,
    pub mean_alpha: f64,
    pub clipped_pct: f64,
    pub blank: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompareResult {
    pub rmse: f64,
    pub psnr: f64,
    pub changed_pct: f64,
    pub diff_path: PathBuf,
    /// Side-by-side a | b | diff PNG.
    pub path: PathBuf,
    pub resized: bool,
}

/// Stats of a PNG/JPEG file; region is in pixels, clamped to the image.
pub fn stats(path: &Path, region: Option<Rect>) -> SumiResult<ImageStats> {
    let image = load_rgba(path)?;
    let image = match region {
        Some(rect) => {
            let (x, y, w, h) = region_bounds(rect, image.width(), image.height())?;
            imageops::crop_imm(&image, x, y, w, h).to_image()
        }
        None => image,
    };
    Ok(measure(&image))
}

/// Compare `a` with `b` (b resized to a's size if needed); write `diff_out` and `side_by_side_out`.
pub fn compare(
    a: &Path,
    b: &Path,
    diff_out: &Path,
    side_by_side_out: &Path,
    threshold: u8,
) -> SumiResult<CompareResult> {
    let image_a = load_rgba(a)?;
    let mut image_b = load_rgba(b)?;
    let (w, h) = image_a.dimensions();
    let resized = image_b.dimensions() != (w, h);
    if resized {
        image_b = imageops::resize(&image_b, w, h, FilterType::Triangle);
    }

    let mut diff = RgbaImage::new(w, h);
    let mut sum_sq = 0f64;
    let mut changed = 0u64;
    for (x, y, pa) in image_a.enumerate_pixels() {
        let pb = image_b.get_pixel(x, y);
        let mut worst = 0u8;
        let mut amplified = [0u8, 0, 0, 255];
        for c in 0..4 {
            let delta = pa[c].abs_diff(pb[c]);
            sum_sq += f64::from(delta).powi(2);
            worst = worst.max(delta);
            if c < 3 {
                amplified[c] = (u32::from(delta) * 4).min(255) as u8;
            }
        }
        if worst > threshold {
            changed += 1;
        }
        diff.put_pixel(x, y, Rgba(amplified));
    }

    let pixels = f64::from(w) * f64::from(h);
    let rmse = (sum_sq / (pixels * 4.0)).sqrt();
    let psnr = if rmse == 0.0 {
        999.0
    } else {
        20.0 * (255.0 / rmse).log10()
    };

    let mut side_by_side = RgbaImage::new(w * 3, h);
    imageops::replace(&mut side_by_side, &image_a, 0, 0);
    imageops::replace(&mut side_by_side, &image_b, i64::from(w), 0);
    imageops::replace(&mut side_by_side, &diff, i64::from(w) * 2, 0);

    save_png(&diff, diff_out)?;
    save_png(&side_by_side, side_by_side_out)?;

    Ok(CompareResult {
        rmse,
        psnr,
        changed_pct: changed as f64 / pixels * 100.0,
        diff_path: diff_out.to_path_buf(),
        path: side_by_side_out.to_path_buf(),
        resized,
    })
}

/// Write a copy of `src` whose longest side is at most `max_size` (never upscales) as PNG.
/// Returns the written size.
pub fn downscale_png(src: &Path, dst: &Path, max_size: u32) -> SumiResult<(u32, u32)> {
    if max_size == 0 {
        return Err(SumiError::validation("max_size must be at least 1"));
    }
    let image = load_rgba(src)?;
    let (w, h) = image.dimensions();
    let longest = w.max(h);
    if longest <= max_size {
        save_png(&image, dst)?;
        return Ok((w, h));
    }
    let scale = f64::from(max_size) / f64::from(longest);
    let nw = ((f64::from(w) * scale).round() as u32).max(1);
    let nh = ((f64::from(h) * scale).round() as u32).max(1);
    let scaled = downscale_premultiplied(&image, nw, nh);
    save_png(&scaled, dst)?;
    Ok((nw, nh))
}

/// An image to show a client: at most `max_side`, as PNG, or as JPEG when `lossy` allows it, the image is
/// opaque and JPEG is less than half the size (photographs; drawings stay PNG).
pub fn attachment(src: &Path, max_side: u32, lossy: bool) -> SumiResult<(Vec<u8>, &'static str)> {
    let mut image = load_rgba(src)?;
    let (w, h) = image.dimensions();
    if w.max(h) > max_side.max(1) {
        let scale = f64::from(max_side.max(1)) / f64::from(w.max(h));
        let nw = ((f64::from(w) * scale).round() as u32).max(1);
        let nh = ((f64::from(h) * scale).round() as u32).max(1);
        image = downscale_premultiplied(&image, nw, nh);
    }
    let encode_err = |e: ImageError| SumiError::io(format!("encoding {}: {e}", src.display()));
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), ImageFormat::Png)
        .map_err(encode_err)?;
    if lossy && image.pixels().all(|p| p.0[3] == 255) {
        let rgb = DynamicImage::ImageRgba8(image).into_rgb8();
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, JPEG_QUALITY)
            .encode_image(&rgb)
            .map_err(encode_err)?;
        if jpeg.len() * 2 < png.len() {
            return Ok((jpeg, "image/jpeg"));
        }
    }
    Ok((png, "image/png"))
}

const JPEG_QUALITY: u8 = 85;

/// Filter in premultiplied 16-bit space so fully transparent pixels contribute no colour.
fn downscale_premultiplied(image: &RgbaImage, nw: u32, nh: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let premultiplied: ImageBuffer<Rgba<u16>, Vec<u16>> = ImageBuffer::from_fn(w, h, |x, y| {
        let p = image.get_pixel(x, y).0;
        let a = u32::from(p[3]);
        let c = |v: u8| (u32::from(v) * a * 257 / 255) as u16;
        Rgba([c(p[0]), c(p[1]), c(p[2]), (a * 257) as u16])
    });
    let filtered = imageops::thumbnail(&premultiplied, nw, nh);
    ImageBuffer::from_fn(nw, nh, |x, y| {
        let p = filtered.get_pixel(x, y).0;
        let a = f64::from(p[3]);
        if p[3] == 0 {
            return Rgba([0, 0, 0, 0]);
        }
        let unpremultiply = |v: u16| (f64::from(v) / a * 255.0).round().clamp(0.0, 255.0) as u8;
        Rgba([
            unpremultiply(p[0]),
            unpremultiply(p[1]),
            unpremultiply(p[2]),
            (a / 257.0).round().clamp(0.0, 255.0) as u8,
        ])
    })
}

/// Composite `path` over a solid colour in place (used for render.preview background when the
/// backend cannot do it natively).
pub fn flatten_onto(path: &Path, rgba: [u8; 4]) -> SumiResult<()> {
    let mut image = load_rgba(path)?;
    let [br, bg, bb, ba] = rgba;
    let back_alpha = f64::from(ba) / 255.0;
    for pixel in image.pixels_mut() {
        let front_alpha = f64::from(pixel[3]) / 255.0;
        let out_alpha = front_alpha + back_alpha * (1.0 - front_alpha);
        if out_alpha == 0.0 {
            *pixel = Rgba([0, 0, 0, 0]);
            continue;
        }
        let back = [br, bg, bb];
        for c in 0..3 {
            let mixed = f64::from(pixel[c]) * front_alpha
                + f64::from(back[c]) * back_alpha * (1.0 - front_alpha);
            pixel[c] = (mixed / out_alpha).round().clamp(0.0, 255.0) as u8;
        }
        pixel[3] = (out_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    let temp = path.with_file_name(format!(
        ".{}.flatten.png",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    save_png(&image, &temp)?;
    sumi_core::sys::replace(&temp, path)
        .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))
}

/// Parse a CSS colour to RGBA8. Accepted forms, case-insensitive:
/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r,g,b)`, `rgba(r,g,b,a)` (channels 0-255 or
/// percent, alpha 0-1 or percent), `transparent`, and the 148 CSS named colours.
pub fn parse_css_color(s: &str) -> Option<[u8; 4]> {
    css::parse(s)
}

fn reader(path: &Path) -> SumiResult<ImageReader<BufReader<File>>> {
    let mut reader = ImageReader::open(path)
        .map_err(|e| io_error(path, e))?
        .with_guessed_format()
        .map_err(|e| io_error(path, e))?;
    // The caller knows how much memory there is.
    reader.no_limits();
    Ok(reader)
}

/// Bytes it takes to decode the file, and to hold it as 8-bit RGBA. Reads only the header.
pub fn decoded_size(path: &Path) -> SumiResult<(u64, u64)> {
    let d = reader(path)?
        .into_decoder()
        .map_err(|e| decode_error(path, e))?;
    let (w, h) = d.dimensions();
    Ok((d.total_bytes(), u64::from(w) * u64::from(h) * 4))
}

fn load_rgba(path: &Path) -> SumiResult<RgbaImage> {
    reader(path)?
        .decode()
        .map(DynamicImage::into_rgba8)
        .map_err(|e| decode_error(path, e))
}

fn io_error(path: &Path, e: std::io::Error) -> SumiError {
    if e.kind() == std::io::ErrorKind::NotFound {
        SumiError::not_found(format!("no such file: {}", path.display()))
    } else {
        SumiError::io(format!("{}: {e}", path.display()))
    }
}

fn decode_error(path: &Path, e: ImageError) -> SumiError {
    match e {
        ImageError::Unsupported(_) => {
            SumiError::unsupported(format!("cannot decode {}: {e}", path.display()))
                .with_hint("PNG and JPEG are supported; convert the image to PNG")
        }
        ImageError::IoError(io) => io_error(path, io),
        other => {
            SumiError::validation(format!("not a readable image: {}: {other}", path.display()))
        }
    }
}

fn save_png(image: &RgbaImage, path: &Path) -> SumiResult<()> {
    image
        .save_with_format(path, ImageFormat::Png)
        .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))
}

/// Clamp a region to the image; pixel coordinates are floored at the origin and ceiled at the
/// far edge.
fn region_bounds(rect: Rect, width: u32, height: u32) -> SumiResult<(u32, u32, u32, u32)> {
    let (w, h) = (f64::from(width), f64::from(height));
    let x0 = rect.x.floor().clamp(0.0, w);
    let y0 = rect.y.floor().clamp(0.0, h);
    let x1 = (rect.x + rect.width).ceil().clamp(0.0, w);
    let y1 = (rect.y + rect.height).ceil().clamp(0.0, h);
    if x1 <= x0 || y1 <= y0 {
        return Err(SumiError::validation(
            "region is empty or lies outside the image",
        ));
    }
    Ok((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

fn measure(image: &RgbaImage) -> ImageStats {
    let (width, height) = image.dimensions();
    let count = f64::from(width) * f64::from(height);
    let first = image.get_pixel(0, 0);
    let mut luma_sum = 0f64;
    let mut alpha_sum = 0f64;
    let mut opaque = 0u64;
    let mut clipped = 0u64;
    let mut blank = true;
    for pixel in image.pixels() {
        let [r, g, b, a] = pixel.0;
        let alpha = f64::from(a) / 255.0;
        luma_sum += (0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b)) * alpha;
        alpha_sum += f64::from(a);
        if a == 255 {
            opaque += 1;
            if [r, g, b].iter().any(|&c| c == 0 || c == 255) {
                clipped += 1;
            }
        }
        blank &= pixel == first;
    }
    ImageStats {
        width,
        height,
        mean_luma: luma_sum / count,
        mean_alpha: alpha_sum / count,
        clipped_pct: if opaque == 0 {
            0.0
        } else {
            clipped as f64 / opaque as f64 * 100.0
        },
        blank,
    }
}

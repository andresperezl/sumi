use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};
use sumi_core::Rect;
use sumi_imaging::{compare, downscale_png, flatten_onto, parse_css_color, stats};
use sumi_protocol::ErrorCode;
use tempfile::TempDir;

fn solid(w: u32, h: u32, px: [u8; 4]) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba(px))
}

fn write(dir: &Path, name: &str, img: &RgbaImage) -> PathBuf {
    let path = dir.join(name);
    img.save(&path).unwrap();
    path
}

fn whole(w: f64, h: f64) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: w,
        height: h,
    }
}

#[test]
fn stats_solid_grey() {
    let dir = TempDir::new().unwrap();
    let path = write(dir.path(), "grey.png", &solid(64, 48, [128, 128, 128, 255]));
    let s = stats(&path, None).unwrap();
    assert_eq!((s.width, s.height), (64, 48));
    assert!((s.mean_luma - 128.0).abs() <= 0.5, "luma {}", s.mean_luma);
    assert_eq!(s.mean_alpha, 255.0);
    assert_eq!(s.clipped_pct, 0.0);
    assert!(s.blank);
}

#[test]
fn stats_transparent_has_zero_alpha() {
    let dir = TempDir::new().unwrap();
    let path = write(dir.path(), "clear.png", &solid(10, 10, [200, 10, 10, 0]));
    let s = stats(&path, None).unwrap();
    assert_eq!(s.mean_alpha, 0.0);
    assert_eq!(s.mean_luma, 0.0);
}

#[test]
fn stats_region_clamps_and_measures_only_region() {
    let dir = TempDir::new().unwrap();
    let mut img = solid(100, 100, [255, 255, 255, 255]);
    for y in 0..100 {
        for x in 0..50 {
            img.put_pixel(x, y, Rgba([0, 0, 0, 255]));
        }
    }
    let path = write(dir.path(), "split.png", &img);

    let left = stats(
        &path,
        Some(Rect {
            x: 0.0,
            y: 0.0,
            width: 50.0,
            height: 100.0,
        }),
    )
    .unwrap();
    assert_eq!((left.width, left.height), (50, 100));
    assert_eq!(left.mean_luma, 0.0);
    assert_eq!(left.clipped_pct, 100.0);
    assert!(left.blank);

    let clamped = stats(&path, Some(whole(500.0, 500.0))).unwrap();
    assert_eq!((clamped.width, clamped.height), (100, 100));
    assert!(!clamped.blank);

    let outside = stats(
        &path,
        Some(Rect {
            x: 200.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
        }),
    );
    assert_eq!(outside.unwrap_err().code, ErrorCode::ValidationError);
}

#[test]
fn stats_missing_file_is_not_found() {
    let dir = TempDir::new().unwrap();
    let err = stats(&dir.path().join("nope.png"), None).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn jpeg_input_decodes() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("photo.jpg");
    image::RgbImage::from_pixel(32, 16, image::Rgb([128, 128, 128]))
        .save_with_format(&path, image::ImageFormat::Jpeg)
        .unwrap();
    let s = stats(&path, None).unwrap();
    assert_eq!((s.width, s.height), (32, 16));
    assert!((s.mean_luma - 128.0).abs() < 2.0, "{}", s.mean_luma);
    assert_eq!(s.mean_alpha, 255.0);
}

#[test]
fn compare_identical_images() {
    let dir = TempDir::new().unwrap();
    let a = write(dir.path(), "a.png", &solid(40, 30, [10, 200, 90, 255]));
    let b = write(dir.path(), "b.png", &solid(40, 30, [10, 200, 90, 255]));
    let r = compare(
        &a,
        &b,
        &dir.path().join("d.png"),
        &dir.path().join("s.png"),
        8,
    )
    .unwrap();
    assert_eq!(r.rmse, 0.0);
    assert_eq!(r.psnr, 999.0);
    assert_eq!(r.changed_pct, 0.0);
    assert!(!r.resized);
    assert_eq!(r.diff_path, dir.path().join("d.png"));
    assert_eq!(r.path, dir.path().join("s.png"));
}

#[test]
fn compare_one_changed_pixel_and_side_by_side_layout() {
    let dir = TempDir::new().unwrap();
    let base = solid(100, 100, [50, 50, 50, 255]);
    let mut changed = base.clone();
    changed.put_pixel(7, 7, Rgba([250, 50, 50, 255]));
    let a = write(dir.path(), "a.png", &base);
    let b = write(dir.path(), "b.png", &changed);
    let side = dir.path().join("side.png");
    let diff = dir.path().join("diff.png");
    let r = compare(&a, &b, &diff, &side, 8).unwrap();
    assert!((r.changed_pct - 0.01).abs() < 1e-9, "{}", r.changed_pct);
    assert!(r.rmse > 0.0 && r.psnr < 999.0);

    let (sw, sh) = image::image_dimensions(&side).unwrap();
    assert_eq!((sw, sh), (300, 100));
    let diff_img = image::open(&diff).unwrap().to_rgba8();
    assert_eq!(diff_img.get_pixel(7, 7).0[0], 255, "200 * 4 clamps to 255");
    assert_eq!(diff_img.get_pixel(0, 0).0, [0, 0, 0, 255]);
}

#[test]
fn compare_resizes_b_and_amplifies_diff() {
    let dir = TempDir::new().unwrap();
    let a = write(dir.path(), "a.png", &solid(60, 40, [100, 100, 100, 255]));
    let b = write(dir.path(), "b.png", &solid(30, 20, [110, 100, 100, 255]));
    let diff = dir.path().join("diff.png");
    let side = dir.path().join("side.png");
    let r = compare(&a, &b, &diff, &side, 8).unwrap();
    assert!(r.resized);
    assert_eq!(image::image_dimensions(&side).unwrap(), (180, 40));
    let d = image::open(&diff).unwrap().to_rgba8();
    assert_eq!(d.get_pixel(5, 5).0, [40, 0, 0, 255]);
    assert!(r.changed_pct > 0.0);
}

#[test]
fn downscale_keeps_aspect_and_never_upscales() {
    let dir = TempDir::new().unwrap();
    let big = write(dir.path(), "big.png", &solid(4000, 3000, [30, 60, 90, 255]));
    let out = dir.path().join("big-small.png");
    let started = std::time::Instant::now();
    let dims = downscale_png(&big, &out, 768).unwrap();
    let elapsed = started.elapsed();
    println!("downscale 4000x3000 -> {dims:?} in {elapsed:?}");
    assert_eq!(dims, (768, 576));
    assert_eq!(image::image_dimensions(&out).unwrap(), (768, 576));
    if !cfg!(debug_assertions) {
        assert!(elapsed.as_millis() < 300, "took {elapsed:?}");
    }

    let small = write(dir.path(), "small.png", &solid(50, 20, [0, 0, 0, 255]));
    let out2 = dir.path().join("small-out.png");
    assert_eq!(downscale_png(&small, &out2, 1024).unwrap(), (50, 20));
    assert_eq!(image::image_dimensions(&out2).unwrap(), (50, 20));
}

#[test]
fn downscale_keeps_alpha() {
    let dir = TempDir::new().unwrap();
    let mut img = solid(200, 100, [0, 0, 0, 0]);
    for y in 0..100 {
        for x in 0..100 {
            img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
    }
    let src = write(dir.path(), "half.png", &img);
    let out = dir.path().join("half-out.png");
    downscale_png(&src, &out, 100).unwrap();
    let back = image::open(&out).unwrap().to_rgba8();
    assert_eq!(back.get_pixel(5, 25).0[3], 255);
    assert_eq!(back.get_pixel(95, 25).0[3], 0);
}

#[test]
fn downscale_does_not_bleed_transparent_colour() {
    let dir = TempDir::new().unwrap();
    let mut img = solid(200, 4, [0, 0, 0, 0]);
    for y in 0..4 {
        for x in 0..102 {
            img.put_pixel(x, y, Rgba([255, 0, 0, 128]));
        }
    }
    let src = write(dir.path(), "edge.png", &img);
    let out = dir.path().join("edge-out.png");
    assert_eq!(downscale_png(&src, &out, 50).unwrap(), (50, 1));
    let back = image::open(&out).unwrap().to_rgba8();
    let edge = back.get_pixel(25, 0).0;
    assert!(
        edge[3] > 0 && edge[3] < 255,
        "no mixed edge pixel: {edge:?}"
    );
    for x in 0..50 {
        let [r, g, b, a] = back.get_pixel(x, 0).0;
        if a > 0 {
            assert!(r >= 250 && g <= 2 && b <= 2, "x={x} {:?}", [r, g, b, a]);
        }
    }
}

#[test]
fn flatten_composites_half_red_over_white() {
    let dir = TempDir::new().unwrap();
    let path = write(dir.path(), "red.png", &solid(4, 4, [255, 0, 0, 128]));
    flatten_onto(&path, [255, 255, 255, 255]).unwrap();
    let px = image::open(&path).unwrap().to_rgba8().get_pixel(1, 1).0;
    assert_eq!(px[3], 255);
    assert_eq!(px[0], 255);
    assert!((i32::from(px[1]) - 128).abs() <= 1, "{px:?}");
    assert!((i32::from(px[2]) - 128).abs() <= 1, "{px:?}");
    assert!(!dir.path().join(".red.png.flatten.png").exists());
}

#[test]
fn parse_css_color_forms() {
    assert_eq!(parse_css_color("#abc"), Some([170, 187, 204, 255]));
    assert_eq!(parse_css_color("#abcd"), Some([170, 187, 204, 221]));
    assert_eq!(parse_css_color("#112233"), Some([0x11, 0x22, 0x33, 255]));
    assert_eq!(parse_css_color("#11223344"), Some([0x11, 0x22, 0x33, 0x44]));
    assert_eq!(parse_css_color("rgb(255, 0, 10)"), Some([255, 0, 10, 255]));
    assert_eq!(parse_css_color("rgb(100%, 0%, 0%)"), Some([255, 0, 0, 255]));
    assert_eq!(parse_css_color("rgba(0,0,255,0.5)"), Some([0, 0, 255, 128]));
    assert_eq!(parse_css_color("rgba(0,0,255,50%)"), Some([0, 0, 255, 128]));
    assert_eq!(parse_css_color("transparent"), Some([0, 0, 0, 0]));
    assert_eq!(
        parse_css_color("  RebeccaPurple "),
        Some([102, 51, 153, 255])
    );
    assert_eq!(parse_css_color("white"), Some([255, 255, 255, 255]));
    assert_eq!(parse_css_color("#12"), None);
    assert_eq!(parse_css_color("#ggg"), None);
    assert_eq!(parse_css_color("#12345"), None);
    assert_eq!(parse_css_color("rgb(1,2)"), None);
    assert_eq!(parse_css_color("rgb(1,2,x)"), None);
    assert_eq!(parse_css_color("notacolour"), None);
    assert_eq!(parse_css_color(""), None);
}

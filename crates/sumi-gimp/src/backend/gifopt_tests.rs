use super::*;
use gif::Repeat;

const W: usize = 64;
const H: usize = 48;

/// Whole frames with "replace" disposal, as GIMP writes them. Index 0 is transparent.
fn write(path: &Path, frames: &[(Vec<u8>, u16)], colors: usize) {
    let palette: Vec<u8> = (0..colors)
        .flat_map(|i| [i as u8, (i * 7) as u8, (i * 13) as u8])
        .collect();
    let mut out = Encoder::new(File::create(path).unwrap(), W as u16, H as u16, &palette).unwrap();
    out.set_repeat(Repeat::Infinite).unwrap();
    for (pixels, delay) in frames {
        out.write_frame(&Frame {
            width: W as u16,
            height: H as u16,
            delay: *delay,
            dispose: DisposalMethod::Background,
            transparent: Some(0),
            buffer: Cow::Borrowed(pixels),
            ..Frame::default()
        })
        .unwrap();
    }
}

/// What a viewer shows, over two turns of the loop on a screen it does not clear in between.
fn played(path: &Path) -> Vec<(Vec<u32>, u16)> {
    let mut out = Vec::new();
    let mut canvas = vec![CLEAR; W * H];
    for _ in 0..2 {
        let mut frames = Frames::open(path).unwrap();
        assert_eq!(frames.decoder.repeat(), Repeat::Infinite);
        frames.canvas = canvas;
        while let Some(s) = frames.next().unwrap() {
            out.push((s.canvas, s.delay));
        }
        canvas = frames.canvas;
    }
    out
}

/// A 12x12 noisy sprite at `x` over `ground` (0 = transparent).
fn sprite(x: usize, ground: u8, colors: usize) -> Vec<u8> {
    let mut f: Vec<u8> = (0..W * H)
        .map(|i| {
            if ground == 0 {
                0
            } else {
                1 + ((i % W + i / W * 3) % (colors - 1)) as u8
            }
        })
        .collect();
    for y in 0..12 {
        for dx in 0..12 {
            f[(y + 10) * W + x + dx] = 1 + ((dx * 5 + y * 11) % (colors - 1)) as u8;
        }
    }
    f
}

fn check(name: &str, frames: &[(Vec<u8>, u16)], colors: usize) -> (u64, u64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    write(&path, frames, colors);
    let (before, size) = (played(&path), std::fs::metadata(&path).unwrap().len());
    optimize(&path).unwrap();
    assert!(played(&path) == before, "{name}: the frames differ");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    (size, std::fs::metadata(&path).unwrap().len())
}

#[test]
fn a_sprite_on_an_opaque_ground_shrinks_to_what_moves() {
    let frames: Vec<_> = (0..20).map(|i| (sprite(i * 2, 1, 64), 8)).collect();
    let (before, after) = check("ground.gif", &frames, 64);
    assert!(after * 4 < before, "{before} -> {after}");
}

#[test]
fn transparency_between_frames_and_across_the_loop_is_kept() {
    let frames: Vec<_> = (0..12)
        .map(|i| (sprite(i * 4, 0, 64), 5 + i as u16))
        .collect();
    check("transparent.gif", &frames, 64);
}

#[test]
fn identical_frames_keep_their_own_durations() {
    let still = sprite(8, 1, 16);
    let frames = [(still.clone(), 3), (still.clone(), 50), (still, 7)];
    let (before, after) = check("still.gif", &frames, 16);
    assert!(after < before);
}

#[test]
fn a_full_palette_and_mixed_changes_are_exact() {
    // All 256 indices in use, pixels turning transparent and opaque, a blank frame.
    let noise = |seed: usize| -> Vec<u8> {
        (0..W * H)
            .map(|i| ((i * 31 + seed * (i % 7 == 0) as usize) % 256) as u8)
            .collect()
    };
    let frames = [
        (noise(0), 4),
        (noise(3), 4),
        (vec![0; W * H], 4),
        (noise(5), 4),
        (noise(5), 4),
    ];
    check("noise.gif", &frames, 256);
}

#[test]
fn what_cannot_be_read_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.gif");
    std::fs::write(&path, b"GIF89a, truncated").unwrap();
    optimize(&path).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"GIF89a, truncated");
}

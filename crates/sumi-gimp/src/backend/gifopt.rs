//! Lossless shrinking of an animated GIF: each frame keeps only what changed. GIMP stores whole frames.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use gif::{ColorOutput, DecodeOptions, Decoder, DisposalMethod, Encoder, Frame};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// A transparent pixel on a canvas; opaque ones are `0xFF_RR_GG_BB`.
const CLEAR: u32 = 0;

/// One frame as a viewer shows it.
struct Shown {
    canvas: Vec<u32>,
    delay: u16,
    palette: Option<Vec<u8>>,
    transparent: Option<u8>,
}

struct Frames {
    decoder: Decoder<BufReader<File>>,
    canvas: Vec<u32>,
    width: usize,
}

impl Frames {
    fn open(path: &Path) -> Result<Self> {
        let mut options = DecodeOptions::new();
        options.set_color_output(ColorOutput::Indexed);
        let decoder = options.read_info(BufReader::new(File::open(path)?))?;
        let width = usize::from(decoder.width());
        let canvas = vec![CLEAR; width * usize::from(decoder.height())];
        Ok(Self {
            decoder,
            canvas,
            width,
        })
    }

    fn next(&mut self) -> Result<Option<Shown>> {
        let global = self.decoder.global_palette().map(<[u8]>::to_vec);
        let Some(f) = self.decoder.read_next_frame()? else {
            return Ok(None);
        };
        let palette = f.palette.as_deref().or(global.as_deref());
        let colors = colors(palette.ok_or("frame without a palette")?);
        let (left, top) = (usize::from(f.left), usize::from(f.top));
        let (w, h) = (usize::from(f.width), usize::from(f.height));
        if left + w > self.width || (top + h) * self.width > self.canvas.len() {
            return Err("frame outside the screen".into());
        }
        let before = (f.dispose == DisposalMethod::Previous).then(|| self.canvas.clone());
        for (y, row) in f.buffer.chunks_exact(w.max(1)).take(h).enumerate() {
            let at = (top + y) * self.width + left;
            for (pixel, &index) in self.canvas[at..at + w].iter_mut().zip(row) {
                if Some(index) != f.transparent {
                    *pixel = *colors.get(usize::from(index)).ok_or("index past palette")?;
                }
            }
        }
        let shown = Shown {
            canvas: self.canvas.clone(),
            delay: f.delay,
            palette: f.palette.clone(),
            transparent: f.transparent,
        };
        match f.dispose {
            DisposalMethod::Background => {
                for y in top..top + h {
                    self.canvas[y * self.width + left..][..w].fill(CLEAR);
                }
            }
            DisposalMethod::Previous => self.canvas = before.unwrap_or_default(),
            _ => {}
        }
        Ok(Some(shown))
    }
}

fn colors(palette: &[u8]) -> Vec<u32> {
    let (triples, _) = palette.as_chunks::<3>();
    triples
        .iter()
        .map(|&[r, g, b]| u32::from_be_bytes([0xff, r, g, b]))
        .collect()
}

#[derive(Clone, Copy)]
struct Rect {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}

impl Rect {
    fn grow(rect: &mut Option<Rect>, x: usize, y: usize) {
        let r = rect.get_or_insert(Rect {
            left: x,
            top: y,
            right: x + 1,
            bottom: y + 1,
        });
        r.left = r.left.min(x);
        r.right = r.right.max(x + 1);
        r.bottom = r.bottom.max(y + 1);
    }

    fn pixels(self, width: usize) -> impl Iterator<Item = usize> {
        (self.top..self.bottom).flat_map(move |y| y * width + self.left..y * width + self.right)
    }
}

/// The frame that turns `base` into `shown`, then leaves what `after` needs.
fn encode(
    shown: &Shown,
    after: Option<&[u32]>,
    base: &mut [u32],
    width: usize,
    global: &[u8],
) -> Result<Frame<'static>> {
    let (mut rect, mut clears) = (None, false);
    for (i, (&now, &before)) in shown.canvas.iter().zip(base.iter()).enumerate() {
        let goes = now != CLEAR && after.is_some_and(|a| a[i] == CLEAR);
        clears |= goes;
        if goes || now != before {
            Rect::grow(&mut rect, i % width, i / width);
        }
    }
    let rect = rect.unwrap_or(Rect {
        left: 0,
        top: 0,
        right: 1,
        bottom: 1,
    });
    let colors = colors(shown.palette.as_deref().unwrap_or(global));
    let mut lookup = HashMap::new();
    for (i, &c) in colors.iter().enumerate().take(256).rev() {
        lookup.insert(c, i as u8);
    }
    if let Some(t) = shown.transparent
        && let Some(&c) = colors.get(usize::from(t))
        && lookup.get(&c) == Some(&t)
    {
        lookup.remove(&c);
        if let Some(other) = colors
            .iter()
            .enumerate()
            .position(|(i, &o)| o == c && i != usize::from(t))
        {
            lookup.insert(c, other as u8);
        }
    }

    // `opaque` repeats unchanged pixels, `sparse` leaves them to the frame before.
    let mut used = [false; 256];
    let mut opaque = Vec::new();
    let mut same = Vec::new();
    let mut can_repeat = true;
    for i in rect.pixels(width) {
        let now = shown.canvas[i];
        let unchanged = now == base[i];
        if now == CLEAR {
            if !unchanged {
                return Err("a pixel would have to be erased".into());
            }
            can_repeat = false;
            opaque.push(0);
        } else {
            match lookup.get(&now) {
                Some(&index) => {
                    opaque.push(index);
                    if !unchanged {
                        used[usize::from(index)] = true;
                    }
                }
                // A colour carried over from a frame with another palette.
                None if unchanged => {
                    can_repeat = false;
                    opaque.push(0);
                }
                None => return Err("colour missing from the palette".into()),
            }
        }
        same.push(unchanged);
    }
    let table = colors.len().next_power_of_two().clamp(2, 256);
    let spare = shown
        .transparent
        .filter(|&t| !used[usize::from(t)])
        .or_else(|| (0..table).find(|&i| !used[i]).map(|i| i as u8));

    let make = |buffer: Vec<u8>, transparent| {
        let mut frame = Frame {
            delay: shown.delay,
            dispose: if clears {
                DisposalMethod::Background
            } else {
                DisposalMethod::Keep
            },
            transparent,
            left: rect.left as u16,
            top: rect.top as u16,
            width: (rect.right - rect.left) as u16,
            height: (rect.bottom - rect.top) as u16,
            palette: shown.palette.clone(),
            buffer: Cow::Owned(buffer),
            ..Frame::default()
        };
        frame.make_lzw_pre_encoded();
        frame
    };
    let sparse = spare.map(|t| {
        let buffer = opaque
            .iter()
            .zip(&same)
            .map(|(&p, &s)| if s { t } else { p });
        make(buffer.collect(), Some(t))
    });
    let whole = can_repeat.then(|| make(opaque.clone(), None));

    base.copy_from_slice(&shown.canvas);
    if clears {
        for i in rect.pixels(width) {
            base[i] = CLEAR;
        }
    }
    [sparse, whole]
        .into_iter()
        .flatten()
        .min_by_key(|f| f.buffer.len())
        .ok_or_else(|| "no way to encode a frame".into())
}

fn shrink(path: &Path) -> Result<Vec<u8>> {
    let mut frames = Frames::open(path)?;
    let (width, height) = (frames.decoder.width(), frames.decoder.height());
    let global = frames.decoder.global_palette().unwrap_or_default().to_vec();
    let mut current = frames.next()?.ok_or("no frames")?;
    let mut encoder = Encoder::new(Vec::new(), width, height, &global)?;
    encoder.set_repeat(frames.decoder.repeat())?;
    // A loop must end on a clear screen if the first frame shows through: not every viewer clears.
    let restart = current
        .canvas
        .contains(&CLEAR)
        .then(|| vec![CLEAR; current.canvas.len()]);
    let mut base = vec![CLEAR; current.canvas.len()];
    loop {
        let next = frames.next()?;
        let after = match &next {
            Some(n) => Some(n.canvas.as_slice()),
            None => restart.as_deref(),
        };
        let frame = encode(&current, after, &mut base, usize::from(width), &global)?;
        encoder.write_lzw_pre_encoded_frame(&frame)?;
        match next {
            Some(n) => current = n,
            None => return Ok(encoder.into_inner()?),
        }
    }
}

/// Rewrite the GIF at `path` smaller, every frame shown as before. Holds a few frames at a time.
/// The file is left alone when it is not a GIF, cannot be read this way or would not shrink. It is
/// nobody's yet: the daemon puts it in place when the export is complete.
pub(super) fn optimize(path: &Path) -> std::io::Result<()> {
    let size = std::fs::metadata(path)?.len();
    match shrink(path) {
        Ok(small) if (small.len() as u64) < size => std::fs::write(path, small),
        _ => Ok(()),
    }
}

#[cfg(test)]
#[path = "gifopt_tests.rs"]
mod tests;

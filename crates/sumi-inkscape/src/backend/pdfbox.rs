//! Exact page sizes, TrimBox, BleedBox and the creation date, added to cairo's PDF as an incremental update: cairo
//! cannot write the boxes and takes the date from its environment at start.

use super::*;
use std::fmt::Write as _;

const POINTS_PER_PX: f64 = 0.75;
const TOLERANCE: f64 = 0.01;
const MAX_STREAM: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(crate) struct Boxes {
    /// x, y, width, height in CSS px from the page's top left corner.
    trim: Option<[f64; 4]>,
    bleed: f64,
}

/// The `trim` and `bleed` options (document user units), if either is given.
pub(crate) fn options(o: &Value, m: &svgdoc::Meta, svg: &str) -> SumiResult<Option<Boxes>> {
    let (trim, bleed) = (o.get("trim"), o.get("bleed").and_then(Value::as_f64));
    if trim.is_none() && bleed.is_none() {
        return Ok(None);
    }
    let [vx, vy, vw, vh] = m.view_box;
    let (mut sx, mut sy) = (m.width_px / vw, m.height_px / vh);
    let (mut dx, mut dy) = (0.0, 0.0);
    if !m.has_view_box {
        (sx, sy) = (1.0, 1.0);
    } else if (sx - sy).abs() > 1e-6 {
        let doc = svgdoc::parse(svg)?;
        match doc.root_element().attribute("preserveAspectRatio") {
            Some("none") => {}
            None | Some("xMidYMid") | Some("xMidYMid meet") => {
                let s = sx.min(sy);
                (dx, dy) = ((m.width_px - vw * s) / 2.0, (m.height_px - vh * s) / 2.0);
                (sx, sy) = (s, s);
            }
            Some(other) => {
                return Err(SumiError::validation(format!(
                    "trim and bleed are not supported with preserveAspectRatio=\"{other}\""
                )));
            }
        }
    }
    let ox = if m.has_view_box { vx } else { 0.0 };
    let oy = if m.has_view_box { vy } else { 0.0 };
    let trim = match trim {
        Some(t) => {
            let get = |k: &str| {
                t.get(k)
                    .and_then(Value::as_f64)
                    .ok_or_else(|| SumiError::validation(format!("trim.{k} must be a number")))
            };
            let (x, y, w, h) = (get("x")?, get("y")?, get("width")?, get("height")?);
            if w <= 0.0 || h <= 0.0 {
                return Err(SumiError::validation(
                    "trim width and height must be above 0",
                ));
            }
            Some([dx + (x - ox) * sx, dy + (y - oy) * sy, w * sx, h * sy])
        }
        None => None,
    };
    let bleed = bleed.unwrap_or(0.0);
    if bleed < 0.0 {
        return Err(SumiError::validation("bleed must not be negative"));
    }
    Ok(Some(Boxes {
        trim,
        bleed: bleed * sx.min(sy),
    }))
}

/// The `date` option as a PDF date: `now`, `YYYY-MM-DD` or `YYYY-MM-DDThh:mm[:ss][Z|+hh:mm]`.
pub(crate) fn date(o: &Value) -> SumiResult<Option<String>> {
    let Some(text) = o.get("date").and_then(Value::as_str) else {
        return Ok(None);
    };
    let text = text.trim();
    if text == "now" {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (y, m, d) = civil(secs / 86_400);
        let s = secs % 86_400;
        return Ok(Some(format!(
            "D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z",
            s / 3600,
            s / 60 % 60,
            s % 60
        )));
    }
    parse_date(text).map(Some).ok_or_else(|| {
        SumiError::validation(format!("date '{text}' is not a date"))
            .with_hint("Use 2026-03-14, 2026-03-14T09:30:00Z, 2026-03-14T09:30:00+01:00 or now.")
    })
}

/// Year, month and day of a count of days since 1970 (Howard Hinnant's algorithm).
fn civil(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        yoe + era * 400 + u64::from(m <= 2),
        m,
        doy - (153 * mp + 2) / 5 + 1,
    )
}

fn parse_date(text: &str) -> Option<String> {
    let digits = |s: &str, n: usize, max: u32| -> Option<u32> {
        (s.len() == n && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())?
            .filter(|v| *v <= max)
    };
    let (day, time) = text
        .split_once('T')
        .map_or((text, None), |(d, t)| (d, Some(t)));
    let mut parts = day.split('-');
    let (y, m, d) = (
        digits(parts.next()?, 4, 9999)?,
        digits(parts.next()?, 2, 12)?,
        digits(parts.next()?, 2, 31)?,
    );
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = match m {
        2 => 28 + u32::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if parts.next().is_some() || m == 0 || d == 0 || d > last {
        return None;
    }
    let Some(time) = time else {
        // Noon is the same day in nearly every time zone a viewer may convert to.
        return Some(format!("D:{y:04}{m:02}{d:02}120000Z"));
    };
    let (clock, zone) = match time.find(['Z', '+', '-']) {
        Some(i) => time.split_at(i),
        None => (time, "Z"),
    };
    let mut parts = clock.split(':');
    let (h, min) = (digits(parts.next()?, 2, 23)?, digits(parts.next()?, 2, 59)?);
    let sec = parts.next().map_or(Some(0), |s| digits(s, 2, 59))?;
    if parts.next().is_some() {
        return None;
    }
    let zone = if zone == "Z" {
        "Z".to_string()
    } else {
        let (zh, zm) = zone[1..].split_once(':')?;
        format!(
            "{}{:02}'{:02}'",
            &zone[..1],
            digits(zh, 2, 14)?,
            digits(zm, 2, 59)?
        )
    };
    Some(format!("D:{y:04}{m:02}{d:02}{h:02}{min:02}{sec:02}{zone}"))
}

/// Width and height in points of each page the document defines: Inkscape rounds those up.
pub(crate) fn page_sizes(m: &svgdoc::Meta, svg: &str) -> SumiResult<Vec<[f64; 2]>> {
    if !svg.contains(":page") {
        return Ok(Vec::new());
    }
    let (ux, uy) = m.units_per_px();
    let doc = svgdoc::parse(svg)?;
    let size = |n: &roxmltree::Node, k: &str| n.attribute(k).and_then(|v| v.trim().parse().ok());
    let pages: Option<Vec<[f64; 2]>> = doc
        .descendants()
        .filter(|n| {
            n.tag_name().name() == "page" && n.tag_name().namespace() == Some(svgdoc::INKSCAPE_NS)
        })
        .map(|n| {
            let (w, h): (f64, f64) = (size(&n, "width")?, size(&n, "height")?);
            Some([w / ux * POINTS_PER_PX, h / uy * POINTS_PER_PX])
        })
        .collect();
    Ok(pages.unwrap_or_default())
}

/// Set exact page `sizes` and the creation date of the PDF at `path`, and add the boxes to its pages.
pub(crate) fn apply(
    path: &Path,
    boxes: Option<Boxes>,
    date: Option<&str>,
    sizes: &[[f64; 2]],
) -> SumiResult<()> {
    let data =
        std::fs::read(path).map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
    let out = update(&data, boxes, date, sizes)?;
    std::fs::write(path, out).map_err(|e| SumiError::io(format!("{}: {e}", path.display())))
}

fn unreadable() -> SumiError {
    SumiError::host(
        "cannot set page boxes or date: the PDF Inkscape wrote has an unexpected structure",
    )
}

#[derive(Clone, Copy)]
enum Entry {
    Free,
    At(usize),
    In(usize, usize),
}

struct Pdf<'a> {
    data: &'a [u8],
    xref: Vec<Entry>,
}

/// What follows `/key` in a dictionary.
fn value<'a>(dict: &'a str, key: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = dict[from..].find(key) {
        let rest = &dict[from + i + key.len()..];
        if !rest.starts_with(|c: char| c.is_ascii_alphanumeric()) {
            return Some(rest.trim_start());
        }
        from += i + key.len();
    }
    None
}

fn integer(s: &str) -> Option<usize> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

/// The numbers of the array that starts `s` (references read as number, generation).
fn array(s: &str) -> Option<Vec<f64>> {
    let body = s.strip_prefix('[')?;
    Some(
        body[..body.find(']')?]
            .split_ascii_whitespace()
            .filter_map(|t| t.parse().ok())
            .collect(),
    )
}

fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).position(|w| w == needle)
}

impl<'a> Pdf<'a> {
    /// The text of the object at `at`, up to its stream or `endobj`, and where the stream starts.
    fn head(&self, at: usize) -> Option<(&'a str, Option<usize>)> {
        let data = self.data.get(at..)?;
        let end = find(data, b"endobj")?;
        let stream = find(&data[..end], b"stream\n");
        let text = std::str::from_utf8(&data[..stream.unwrap_or(end)]).ok()?;
        let body = text.split_once(" obj")?.1;
        Some((body.trim(), stream.map(|s| at + s + 7)))
    }

    fn stream(&self, dict: &str, start: usize) -> Option<Vec<u8>> {
        let length = value(dict, "/Length")?;
        let mut tokens = length.split_ascii_whitespace();
        let first = integer(tokens.next()?)?;
        let length = if tokens.next() == Some("0") && tokens.next().is_some_and(|t| t == "R") {
            integer(&self.object(first)?)?
        } else {
            first
        };
        let raw = self.data.get(start..start.checked_add(length)?)?;
        if value(dict, "/DecodeParms").is_some() {
            return None;
        }
        match value(dict, "/Filter") {
            None => Some(raw.to_vec()),
            Some(f) if f.starts_with("/FlateDecode") => {
                miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(raw, MAX_STREAM).ok()
            }
            Some(_) => None,
        }
    }

    fn object(&self, number: usize) -> Option<String> {
        match *self.xref.get(number)? {
            Entry::Free => None,
            Entry::At(at) => Some(self.head(at)?.0.to_string()),
            Entry::In(container, index) => {
                let Entry::At(at) = *self.xref.get(container)? else {
                    return None;
                };
                let (dict, start) = self.head(at)?;
                let body = String::from_utf8(self.stream(dict, start?)?).ok()?;
                let first = integer(value(dict, "/First")?)?;
                let offsets: Vec<usize> = body
                    .get(..first)?
                    .split_ascii_whitespace()
                    .filter_map(|t| t.parse().ok())
                    .collect();
                let from = first + offsets.get(index * 2 + 1)?;
                let to = offsets.get(index * 2 + 3).map_or(body.len(), |o| first + o);
                Some(body.get(from..to)?.trim().to_string())
            }
        }
    }

    fn pages(&self, node: usize, depth: usize, out: &mut Vec<(usize, String)>) -> Option<()> {
        if depth > 16 || out.len() > 10_000 {
            return None;
        }
        let dict = self.object(node)?;
        match value(&dict, "/Kids") {
            Some(kids) => {
                for pair in array(kids)?.chunks(2) {
                    self.pages(pair[0] as usize, depth + 1, out)?;
                }
            }
            None => out.push((node, dict)),
        }
        Some(())
    }
}

fn update(
    data: &[u8],
    boxes: Option<Boxes>,
    date: Option<&str>,
    sizes: &[[f64; 2]],
) -> SumiResult<Vec<u8>> {
    let previous = data
        .windows(9)
        .rposition(|w| w == b"startxref")
        .and_then(|at| std::str::from_utf8(&data[at + 9..]).ok())
        .and_then(|t| integer(t.trim_start()))
        .ok_or_else(unreadable)?;
    let mut pdf = Pdf {
        data,
        xref: Vec::new(),
    };
    let (trailer, start) = pdf.head(previous).ok_or_else(unreadable)?;
    let size = value(trailer, "/Size")
        .and_then(integer)
        .filter(|n| *n < 1_000_000)
        .ok_or_else(unreadable)?;
    let widths = value(trailer, "/W")
        .and_then(array)
        .ok_or_else(unreadable)?;
    let (root, info) = (value(trailer, "/Root"), value(trailer, "/Info"));
    let reference = |v: Option<&str>| v.and_then(integer);
    let (root, info) = (reference(root).ok_or_else(unreadable)?, reference(info));
    if widths.len() != 3 || value(trailer, "/Index").is_some() || value(trailer, "/Prev").is_some()
    {
        return Err(unreadable());
    }
    let widths: Vec<usize> = widths.iter().map(|w| *w as usize).collect();
    let table = start
        .and_then(|s| pdf.stream(trailer, s))
        .ok_or_else(unreadable)?;
    let row = widths.iter().sum::<usize>().max(1);
    pdf.xref = table
        .chunks_exact(row)
        .map(|r| {
            let mut at = 0;
            let [kind, a, b] = [0, 1, 2].map(|i| {
                let n = r[at..at + widths[i]]
                    .iter()
                    .fold(0usize, |n, byte| n << 8 | *byte as usize);
                at += widths[i];
                n
            });
            match kind {
                1 => Entry::At(a),
                2 => Entry::In(a, b),
                _ => Entry::Free,
            }
        })
        .collect();

    let mut out = data.to_vec();
    let mut offsets: Vec<(usize, usize)> = Vec::new();
    if let Some(date) = date {
        let number = info.ok_or_else(unreadable)?;
        let dict = pdf.object(number).ok_or_else(unreadable)?;
        let old = value(&dict, "/CreationDate")
            .and_then(|v| v.get(..=v.find(')')?))
            .filter(|v| v.starts_with('('))
            .ok_or_else(unreadable)?;
        let dict = dict.replacen(old, &format!("({date})"), 1);
        out.push(b'\n');
        offsets.push((number, out.len()));
        out.extend_from_slice(format!("{number} 0 obj\n{dict}\nendobj").as_bytes());
    }
    let mut pages = Vec::new();
    if boxes.is_some() || !sizes.is_empty() {
        let pages_root = pdf
            .object(root)
            .and_then(|c| reference(value(&c, "/Pages")))
            .ok_or_else(unreadable)?;
        pdf.pages(pages_root, 0, &mut pages)
            .ok_or_else(unreadable)?;
    }
    let sizes = if sizes.len() == pages.len() {
        sizes
    } else {
        &[]
    };
    for (i, (number, mut dict)) in pages.into_iter().enumerate() {
        let mut media = value(&dict, "/MediaBox")
            .and_then(array)
            .filter(|b| b.len() == 4)
            .ok_or_else(unreadable)?;
        let fmt = |b: [f64; 4]| {
            let r = |v: f64| (v * 10_000.0).round() / 10_000.0;
            format!("[ {} {} {} {} ]", r(b[0]), r(b[1]), r(b[2]), r(b[3]))
        };
        if let Some([w, h]) = sizes.get(i) {
            let over = [media[2] - media[0] - w, media[3] - media[1] - h];
            if over.iter().all(|o| (-TOLERANCE..1.0).contains(o)) {
                // Inkscape draws from the top left corner.
                media[2] = media[0] + w;
                media[1] = media[3] - h;
                let old = value(&dict, "/MediaBox")
                    .and_then(|v| v.get(..=v.find(']')?))
                    .ok_or_else(unreadable)?;
                dict = dict.replacen(old, &fmt([media[0], media[1], media[2], media[3]]), 1);
            }
        }
        let body = dict.strip_suffix(">>").ok_or_else(unreadable)?;
        let boxes = match boxes {
            Some(b) => {
                let (trim, bleed) = page_boxes(&media, b)?;
                format!("   /TrimBox {}\n   /BleedBox {}\n", fmt(trim), fmt(bleed))
            }
            None => String::new(),
        };
        out.push(b'\n');
        offsets.push((number, out.len()));
        out.extend_from_slice(format!("{number} 0 obj\n{body}{boxes}>>\nendobj").as_bytes());
    }
    out.push(b'\n');
    let xref_at = out.len();
    offsets.push((size, xref_at));
    offsets.sort_unstable();
    let mut index = String::new();
    let mut entries = Vec::new();
    for (number, at) in offsets {
        let _ = write!(index, "{number} 1 ");
        entries.push(1u8);
        entries.extend_from_slice(&(at as u32).to_be_bytes());
        entries.extend_from_slice(&[0, 0]);
    }
    let info = info.map_or(String::new(), |i| format!(" /Info {i} 0 R"));
    out.extend_from_slice(
        format!(
            "{size} 0 obj\n<< /Type /XRef /Size {} /Index [ {index}] /W [1 4 2] /Root {root} 0 R{info} /Prev {previous} /Length {} >>\nstream\n",
            size + 1,
            entries.len()
        )
        .as_bytes(),
    );
    out.extend_from_slice(&entries);
    out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{xref_at}\n%%EOF\n").as_bytes());
    Ok(out)
}

/// PDF coordinates (origin bottom left) of the trim and bleed boxes on a page.
fn page_boxes(media: &[f64], boxes: Boxes) -> SumiResult<([f64; 4], [f64; 4])> {
    let [left, bottom, right, top] = [media[0], media[1], media[2], media[3]];
    let bleed = boxes.bleed * POINTS_PER_PX;
    let trim = match boxes.trim {
        Some([x, y, w, h]) => {
            let [x, y, w, h] = [x, y, w, h].map(|v| v * POINTS_PER_PX);
            [left + x, top - y - h, left + x + w, top - y]
        }
        None => [left + bleed, bottom + bleed, right - bleed, top - bleed],
    };
    let out = [
        trim[0] - bleed,
        trim[1] - bleed,
        trim[2] + bleed,
        trim[3] + bleed,
    ];
    if out[0] < left - TOLERANCE
        || out[1] < bottom - TOLERANCE
        || out[2] > right + TOLERANCE
        || out[3] > top + TOLERANCE
        || trim[0] >= trim[2]
        || trim[1] >= trim[3]
    {
        return Err(
            SumiError::validation("the trim box and its bleed must lie inside the page")
                .with_hint("Make the page the finished size plus bleed on every side."),
        );
    }
    let inside = |b: [f64; 4]| {
        [
            b[0].max(left),
            b[1].max(bottom),
            b[2].min(right),
            b[3].min(top),
        ]
    };
    Ok((inside(trim), inside(out)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let d = |t: &str| date(&json!({"date": t})).ok().flatten();
        assert_eq!(d("2026-12-20").unwrap(), "D:20261220120000Z");
        assert_eq!(d("2024-02-29T09:30").unwrap(), "D:20240229093000Z");
        assert_eq!(
            d("2026-03-14T09:30:05-05:30").unwrap(),
            "D:20260314093005-05'30'"
        );
        assert!(d("now").unwrap().starts_with("D:20"));
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_512), (2026, 2, 28));
        for bad in [
            "",
            "today",
            "2026-02-29",
            "2026-13-01",
            "2026-1-1",
            "20260101",
            "2026-01-01T25:00",
            "2026-01-01T10:00+1",
            "2026-01-01)/X(",
            "2026-01-01T10:00é",
        ] {
            assert!(d(bad).is_none(), "{bad}");
        }
    }
}

//! `inkscape.trace`: a PNG or JPEG becomes filled `<path>` elements.
//!
//! sumi decodes the image, thresholds it to a 1-bit bitmap it writes itself and pipes that
//! bitmap to the fixed `potrace` binary; only the `d` of the path potrace answers with is read
//! back (a strict tokenizer re-emits it in the target box), so no agent text reaches the
//! command line and no potrace markup reaches the document. Inkscape itself is not involved.

use super::*;
use std::io::Cursor;
use std::os::unix::process::CommandExt;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};

const MAX_SIDE: u32 = 65_535;
/// Held per pixel while decoding: RGBA, RGBA again, and one value.
const BYTES_PER_PIXEL: u64 = 9;
const MAX_LEVELS: usize = 8;
/// Bytes read from potrace's stdout before the run is declared runaway.
const MAX_POTRACE_OUT: usize = 48 << 20;
/// Bytes of `d` accepted per traced level.
const MAX_PATH_BYTES: usize = 16 << 20;
const MAX_STDERR: usize = 16 << 10;
const MAX_TIME: Duration = Duration::from_secs(60);
const SVG_NS: &str = "http://www.w3.org/2000/svg";

// ---------------------------------------------------------------------- parameters

struct Level {
    threshold: f64,
    color: Option<(String, f64)>,
    opacity: Option<f64>,
}

struct Opts {
    path: PathBuf,
    levels: Vec<Level>,
    alpha_source: bool,
    /// Blend translucent pixels in linear light; None: as the file says.
    linear: Option<bool>,
    invert: bool,
    turdsize: u32,
    alphamax: f64,
    opttolerance: f64,
    optimize: bool,
    color: (String, f64),
    id: Option<String>,
    parent: Option<String>,
    x: f64,
    y: f64,
    width: Option<f64>,
    height: Option<f64>,
}

fn num(p: &Value, key: &str) -> SumiResult<Option<f64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_f64() {
            Some(n) if n.is_finite() => Ok(Some(n)),
            _ => Err(SumiError::validation(format!("'{key}' must be a number"))),
        },
    }
}

fn in_range(key: &str, v: f64, lo: f64, hi: f64) -> SumiResult<f64> {
    if (lo..=hi).contains(&v) {
        Ok(v)
    } else {
        Err(SumiError::validation(format!(
            "'{key}' is {v}, expected {lo} to {hi}"
        )))
    }
}

fn colour(key: &str, v: &Value) -> SumiResult<(String, f64)> {
    let s = v
        .as_str()
        .ok_or_else(|| SumiError::validation(format!("'{key}' must be a colour string")))?;
    if matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "none" | "transparent"
    ) {
        return Err(SumiError::validation(format!(
            "'{key}': {s} would trace invisible paths"
        )));
    }
    super::ops::parse_color(s).ok_or_else(|| {
        SumiError::validation(format!("'{key}': '{s}' is not a colour")).with_hint(
            "Use #rgb, #rrggbb, rgb(r, g, b) or a basic colour name (black, red, navy, ...).",
        )
    })
}

fn valid_id(id: &str) -> bool {
    let mut c = id.chars();
    id.len() <= 128
        && c.next()
            .is_some_and(|f| f.is_ascii_alphabetic() || f == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn parse_opts(p: &Value) -> SumiResult<Opts> {
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| SumiError::validation("'path' is required"))?;
    let threshold = num(p, "threshold")?;
    let mut levels = Vec::new();
    match p.get("levels") {
        None | Some(Value::Null) => levels.push(Level {
            threshold: in_range("threshold", threshold.unwrap_or(0.5), 0.0, 1.0)?,
            color: None,
            opacity: None,
        }),
        Some(v) => {
            if threshold.is_some() {
                return Err(SumiError::validation(
                    "give either threshold or levels, not both",
                ));
            }
            let arr = v
                .as_array()
                .filter(|a| (1..=MAX_LEVELS).contains(&a.len()))
                .ok_or_else(|| {
                    SumiError::validation(format!("'levels' needs 1 to {MAX_LEVELS} entries"))
                })?;
            for (i, l) in arr.iter().enumerate() {
                let t = num(l, "threshold")?.ok_or_else(|| {
                    SumiError::validation(format!("levels[{i}].threshold is required"))
                })?;
                levels.push(Level {
                    threshold: in_range(&format!("levels[{i}].threshold"), t, 0.0, 1.0)?,
                    color: match l.get("color") {
                        None | Some(Value::Null) => None,
                        Some(c) => Some(colour(&format!("levels[{i}].color"), c)?),
                    },
                    opacity: match num(l, "opacity")? {
                        Some(o) => Some(in_range(&format!("levels[{i}].opacity"), o, 0.0, 1.0)?),
                        None => None,
                    },
                });
            }
        }
    }
    let source = p.get("source").and_then(Value::as_str).unwrap_or("luma");
    if !["luma", "alpha"].contains(&source) {
        return Err(SumiError::validation(format!(
            "'source' is '{source}', expected luma or alpha"
        )));
    }
    let linear = match p.get("alpha_blend").and_then(Value::as_str) {
        None | Some("auto") => None,
        Some("linear") => Some(true),
        Some("srgb") => Some(false),
        Some(v) => {
            return Err(SumiError::validation(format!(
                "'alpha_blend' is '{v}', expected auto, linear or srgb"
            )));
        }
    };
    let turdsize =
        match p.get("turdsize") {
            None | Some(Value::Null) => 2,
            Some(v) => v.as_u64().filter(|n| *n <= 1_000_000).ok_or_else(|| {
                SumiError::validation("'turdsize' must be an integer 0 to 1000000")
            })? as u32,
        };
    let id = match p.get("id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v.as_str().filter(|s| valid_id(s)).ok_or_else(|| {
                SumiError::validation(
                    "'id' must start with a letter or _ and use only letters, digits, _ - . (at most 128)",
                )
            })?;
            Some(s.to_string())
        }
    };
    let dim = |key: &str| -> SumiResult<Option<f64>> {
        match num(p, key)? {
            Some(v) if v <= 0.0 || v > 1e9 => Err(SumiError::validation(format!(
                "'{key}' must be greater than 0 and at most 1e9"
            ))),
            other => Ok(other),
        }
    };
    let pos =
        |key: &str| -> SumiResult<f64> { in_range(key, num(p, key)?.unwrap_or(0.0), -1e9, 1e9) };
    Ok(Opts {
        path: PathBuf::from(path),
        levels,
        alpha_source: source == "alpha",
        linear,
        invert: p.get("invert").and_then(Value::as_bool).unwrap_or(false),
        turdsize,
        alphamax: in_range("alphamax", num(p, "alphamax")?.unwrap_or(1.0), 0.0, 1.3334)?,
        opttolerance: in_range(
            "opttolerance",
            num(p, "opttolerance")?.unwrap_or(0.2),
            0.0,
            10.0,
        )?,
        optimize: p
            .get("optimize_curves")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        color: match p.get("color") {
            None | Some(Value::Null) => ("#000000".into(), 1.0),
            Some(c) => colour("color", c)?,
        },
        id,
        parent: p.get("parent").and_then(Value::as_str).map(str::to_string),
        x: pos("x")?,
        y: pos("y")?,
        width: dim("width")?,
        height: dim("height")?,
    })
}

// ---------------------------------------------------------------------- image

struct Ink {
    width: u32,
    height: u32,
    /// Per pixel, 0 = most ink (black or opaque), 255 = none (white or transparent).
    value: Vec<u8>,
    /// How translucent pixels were put on white, if there are any.
    blend: Option<&'static str>,
}

/// GIMP shows translucent pixels blended in linear light, where SVG and browsers do it in sRGB;
/// sumi's GIMP exports say so in a text chunk.
fn tagged_linear(png: &[u8]) -> bool {
    let mut at = 8;
    while let Some(head) = png.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let body = png.get(at + 8..(at + 8).saturating_add(len));
        match (&head[4..], body) {
            (b"tEXt", Some(b"sumi:alpha\0linear")) => return true,
            (b"IDAT", _) | (_, None) => return false,
            _ => at += 12 + len,
        }
    }
    false
}

fn decode(path: &Path, alpha_source: bool, linear: Option<bool>) -> SumiResult<Ink> {
    // O_NONBLOCK so that opening a FIFO or device cannot hang the daemon; the type is checked on
    // the open descriptor, not on the name.
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
    }
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            SumiError::not_found(format!("{}: not found", path.display()))
        }
        _ => SumiError::io(format!("{}: {e}", path.display())),
    })?;
    let meta = file
        .metadata()
        .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(SumiError::validation(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    let room = sumi_core::memory::physical_memory() / 4;
    let max_pixels = room / BYTES_PER_PIXEL;
    if meta.len() > room {
        return Err(SumiError::resource(format!(
            "{} is larger than {} MiB",
            path.display(),
            room >> 20
        )));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    (&mut file)
        .take(room + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| SumiError::io(format!("{}: {e}", path.display())))?;
    let not_image = |why: String| {
        SumiError::validation(format!("{} cannot be traced: {why}", path.display()))
            .with_hint("inkscape.trace reads PNG and JPEG files; export other formats to PNG first (gimp doc.export).")
    };
    let reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| not_image(e.to_string()))?;
    if !matches!(
        reader.format(),
        Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
    ) {
        return Err(not_image("it is not a PNG or JPEG file".into()));
    }
    let (w, h) = reader
        .into_dimensions()
        .map_err(|e| not_image(e.to_string()))?;
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > max_pixels {
        return Err(SumiError::resource(format!(
            "the image is {w}x{h} pixels; the limit is {MAX_SIDE} on a side and, with this machine's memory, {} megapixels",
            max_pixels / 1_000_000
        ))
        .with_hint("Scale the image down first (gimp.image.scale), tracing does not need more than the detail you want to keep."));
    }
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| not_image(e.to_string()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(room);
    reader.limits(limits);
    let rgba = reader
        .decode()
        .map_err(|e| not_image(e.to_string()))?
        .to_rgba8();
    let linear = linear.unwrap_or_else(|| tagged_linear(&bytes));
    drop(bytes);
    let light: Vec<f32> = (0..256)
        .map(|v| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        })
        .collect();
    let encode = |v: f32| {
        255.0
            * if v <= 0.003_130_8 {
                v * 12.92
            } else {
                1.055 * v.powf(1.0 / 2.4) - 0.055
            }
    };
    let mut translucent = false;
    let value = rgba
        .pixels()
        .map(|p| {
            let [r, g, b, a] = p.0;
            let a = a as f32 / 255.0;
            if alpha_source {
                return (255.0 * (1.0 - a)).round() as u8;
            }
            translucent |= p.0[3] % 255 != 0;
            let on_white = |c: u8| {
                if linear && p.0[3] < 255 {
                    encode(light[c as usize] * a + 1.0 - a)
                } else {
                    c as f32 * a + 255.0 * (1.0 - a)
                }
            };
            (0.2126 * on_white(r) + 0.7152 * on_white(g) + 0.0722 * on_white(b))
                .round()
                .clamp(0.0, 255.0) as u8
        })
        .collect();
    Ok(Ink {
        width: w,
        height: h,
        value,
        blend: translucent.then_some(if linear { "linear" } else { "srgb" }),
    })
}

/// Darkest, median and lightest value (0 black .. 1 white), so thresholds can be chosen to fit.
fn tones(ink: &Ink) -> Value {
    let mut hist = [0u64; 256];
    for v in &ink.value {
        hist[*v as usize] += 1;
    }
    let lo = hist.iter().position(|n| *n > 0).unwrap_or(0);
    let hi = hist.iter().rposition(|n| *n > 0).unwrap_or(0);
    let half = ink.value.len() as u64 / 2;
    let mut seen = 0;
    let mid = hist
        .iter()
        .position(|n| {
            seen += n;
            seen > half
        })
        .unwrap_or(0);
    let f = |v: usize| (v as f64 / 255.0 * 1e3).round() / 1e3;
    json!({"min": f(lo), "median": f(mid), "max": f(hi)})
}

/// Packed PBM (P4) of the pixels that are ink at `threshold`, and how many there are.
fn bitmap(ink: &Ink, threshold: f64, invert: bool) -> (Vec<u8>, u64) {
    let cut = threshold * 255.0;
    let row = (ink.width as usize).div_ceil(8);
    let head = format!("P4\n{} {}\n", ink.width, ink.height);
    let mut out = Vec::with_capacity(head.len() + row * ink.height as usize);
    out.extend_from_slice(head.as_bytes());
    let mut count = 0u64;
    for line in ink.value.chunks(ink.width as usize) {
        let start = out.len();
        out.resize(start + row, 0);
        for (x, v) in line.iter().enumerate() {
            if ((*v as f64) < cut) != invert {
                out[start + x / 8] |= 0x80 >> (x % 8);
                count += 1;
            }
        }
    }
    (out, count)
}

// ---------------------------------------------------------------------- potrace

pub(crate) struct Potrace {
    binary: PathBuf,
    pub(crate) version: String,
}

/// The configured binary, checked once: absolute, a regular executable file, `potrace 1.x`.
pub(crate) fn locate(binary: &Path) -> SumiResult<Potrace> {
    let missing = |why: String| {
        SumiError::host_unavailable(format!(
            "inkscape.trace needs potrace, which is not usable: {why}"
        ))
        .with_hint("Install potrace 1.16 (`pacman -S potrace`, `apt install potrace`) or point SUMI_POTRACE_BINARY at it; `sumi doctor` reports the state. Nothing else in sumi needs it.")
        .with_detail("binary", json!(binary))
    };
    if !binary.is_absolute() {
        return Err(missing(format!(
            "{} is not an absolute path",
            binary.display()
        )));
    }
    let meta =
        std::fs::metadata(binary).map_err(|e| missing(format!("{}: {e}", binary.display())))?;
    {
        use std::os::unix::fs::PermissionsExt;
        if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
            return Err(missing(format!(
                "{} is not an executable file",
                binary.display()
            )));
        }
    }
    let out = Command::new(binary)
        .arg("--version")
        .env_clear()
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .output()
        .map_err(|e| missing(format!("{}: {e}", binary.display())))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().next().unwrap_or("").trim();
    if !line.starts_with("potrace 1.") {
        return Err(missing(format!(
            "{} answered '{}' to --version, expected 'potrace 1.x'",
            binary.display(),
            line.chars().take(80).collect::<String>()
        )));
    }
    Ok(Potrace {
        binary: binary.to_path_buf(),
        version: line.chars().take(200).collect(),
    })
}

struct Params {
    turdsize: u32,
    alphamax: f64,
    opttolerance: f64,
    optimize: bool,
}

impl Potrace {
    /// Fixed arguments plus numbers that were validated to be finite and in range.
    fn args(p: &Params) -> Vec<String> {
        let mut a: Vec<String> = ["-b", "svg", "--flat", "-u", "100", "-t"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        a.push(p.turdsize.to_string());
        a.push("-a".into());
        a.push(format!("{:.4}", p.alphamax));
        a.push("-O".into());
        a.push(format!("{:.4}", p.opttolerance));
        if !p.optimize {
            a.push("-n".into());
        }
        a.extend(["-o".into(), "-".into()]);
        a
    }

    /// Runs potrace on `bitmap` (stdin) and returns its stdout. The child gets its own process
    /// group, no environment, resource limits, and is killed on timeout, on runaway output and
    /// when sumi dies.
    fn run(&self, p: &Params, bitmap: Vec<u8>, until: Instant, cwd: &Path) -> SumiResult<Vec<u8>> {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(timeout_error(None));
        }
        let cpu = left.as_secs() + 2;
        let mut cmd = Command::new(&self.binary);
        cmd.args(Self::args(p))
            .env_clear()
            .env("LC_ALL", "C")
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let daemon_pid = std::process::id() as libc::pid_t;
        let memory = sumi_core::memory::physical_memory();
        // SAFETY: only async-signal-safe libc calls between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                if libc::getppid() != daemon_pid {
                    libc::_exit(1);
                }
                let lim = |res: libc::__rlimit_resource_t, v: u64| {
                    let l = libc::rlimit {
                        rlim_cur: v,
                        rlim_max: v,
                    };
                    libc::setrlimit(res, &l);
                };
                lim(libc::RLIMIT_CORE, 0);
                lim(libc::RLIMIT_CPU, cpu);
                lim(libc::RLIMIT_AS, memory);
                lim(libc::RLIMIT_NOFILE, 32);
                lim(libc::RLIMIT_FSIZE, 1 << 20);
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| {
            SumiError::host_unavailable(format!("cannot start {}: {e}", self.binary.display()))
                .with_hint("Check SUMI_POTRACE_BINARY and `sumi doctor`.")
        })?;
        let pgid = child.id() as libc::pid_t;
        let mut stdin = child.stdin.take().expect("piped");
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        let over = std::sync::Arc::new(AtomicBool::new(false));
        // Pipe threads report through channels so a pipe held open by a stray descendant can
        // never block the daemon past the deadline.
        let (wtx, wrx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bitmap);
            drop(stdin);
            let _ = wtx.send(());
        });
        let flag = over.clone();
        let (otx, orx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = vec![0u8; 64 << 10];
            loop {
                match stdout.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        out.extend_from_slice(&buf[..n]);
                        if out.len() > MAX_POTRACE_OUT {
                            flag.store(true, Ordering::SeqCst);
                            break;
                        }
                    }
                }
            }
            let _ = otx.send(out);
        });
        let (etx, erx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut keep = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if keep.len() < MAX_STDERR {
                    keep.extend_from_slice(&buf[..n.min(MAX_STDERR - keep.len())]);
                }
            }
            let _ = etx.send(keep);
        });
        let kill_group = |child: &mut Child| {
            // SAFETY: the child has not been reaped, so its process group id is still ours.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            child.wait().ok()
        };
        let mut failure: Option<SumiError> = None;
        let status = loop {
            match exited(pgid) {
                // Whatever potrace left behind in its group goes with it, before the leader is
                // reaped and the group id could be reused.
                Ok(true) => break kill_group(&mut child),
                Ok(false) => {}
                Err(e) => {
                    failure = Some(SumiError::host(format!("waiting for potrace: {e}")));
                    kill_group(&mut child);
                    break None;
                }
            }
            if over.load(Ordering::SeqCst) {
                kill_group(&mut child);
                break None;
            }
            if Instant::now() >= until {
                failure = Some(timeout_error(Some(pgid)));
                kill_group(&mut child);
                break None;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let grace = until.max(Instant::now()) + Duration::from_secs(2);
        let left = || grace.saturating_duration_since(Instant::now());
        let _ = wrx.recv_timeout(left());
        let out = orx.recv_timeout(left());
        let err = erx.recv_timeout(left()).unwrap_or_default();
        if failure.is_none() && out.is_err() {
            failure = Some(bad_output(
                "its output stayed open after it exited (a process outside its group holds it)",
            ));
        }
        let out = out.unwrap_or_default();
        if failure.is_none() && over.load(Ordering::SeqCst) {
            failure = Some(
                SumiError::resource(format!(
                    "potrace produced more than {} MiB of output and was killed",
                    MAX_POTRACE_OUT >> 20
                ))
                .with_hint("Raise turdsize or trace a smaller image."),
            );
        }
        if let Some(e) = failure {
            return Err(e);
        }
        let Some(status) = status else {
            return Err(SumiError::host("potrace exited but could not be reaped"));
        };
        if !status.success() {
            let note: String = String::from_utf8_lossy(&err)
                .chars()
                .filter(|c| !c.is_control() || *c == '\n')
                .take(400)
                .collect();
            return Err(
                SumiError::host(format!("potrace failed ({status}): {}", note.trim()))
                    .with_detail("host_message", json!(note)),
            );
        }
        Ok(out)
    }
}

/// Whether `pid` has exited, without reaping it (so its process group id stays reserved).
fn exited(pid: libc::pid_t) -> std::io::Result<bool> {
    // SAFETY: waitid writes only into the zeroed siginfo we own.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: si_pid is valid for the CLD_* codes waitid reports; it is 0 if nothing changed.
    Ok(unsafe { info.si_pid() } != 0)
}

fn timeout_error(pgid: Option<libc::pid_t>) -> SumiError {
    let mut e = SumiError::timeout(
        "potrace did not finish in time and was killed (the document is unchanged)",
    )
    .with_hint("Trace a smaller image, raise turdsize, or set optimize_curves false.")
    .with_detail("reason", json!("timeout"));
    if let Some(p) = pgid {
        e = e.with_detail("pid", json!(p));
    }
    e
}

// ---------------------------------------------------------------------- potrace output

struct Traced {
    d: String,
    subpaths: usize,
    nodes: usize,
}

struct Placement {
    /// Image pixels to user units.
    kx: f64,
    ky: f64,
    x: f64,
    y: f64,
    decimals: usize,
}

fn bad_output(why: impl std::fmt::Display) -> SumiError {
    SumiError::host(format!("unexpected potrace output: {why}"))
}

/// `translate(a,b) scale(c,d)` and nothing else.
fn parse_transform(s: &str) -> Option<[f64; 4]> {
    let s = s.trim();
    let rest = s.strip_prefix("translate(")?;
    let (t, rest) = rest.split_once(')')?;
    let rest = rest.trim().strip_prefix("scale(")?;
    let (sc, tail) = rest.split_once(')')?;
    if !tail.trim().is_empty() {
        return None;
    }
    let two = |v: &str| -> Option<(f64, f64)> {
        let mut it = v.split(',').map(|n| n.trim().parse::<f64>().ok());
        let (a, b) = (it.next()??, it.next()??);
        (it.next().is_none() && a.is_finite() && b.is_finite()).then_some((a, b))
    };
    let (tx, ty) = two(t)?;
    let (sx, sy) = two(sc)?;
    Some([tx, ty, sx, sy])
}

struct Tok<'a> {
    s: &'a [u8],
    i: usize,
}

impl Tok<'_> {
    fn skip(&mut self) {
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.i += 1;
        }
    }
    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        c.is_ascii_alphabetic().then(|| {
            self.i += 1;
            c
        })
    }
    fn number(&mut self) -> Option<f64> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let mut digits = 0;
        while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
            self.i += 1;
            digits += 1;
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            while self.s.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
                digits += 1;
            }
        }
        if digits == 0 {
            self.i = start;
            return None;
        }
        let v: f64 = std::str::from_utf8(&self.s[start..self.i])
            .ok()?
            .parse()
            .ok()?;
        (v.is_finite() && v.abs() < 1e12).then_some(v)
    }
    fn more_numbers(&mut self) -> bool {
        self.skip();
        self.s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.'))
    }
    fn done(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }
}

fn fmt_fixed(n: i64, decimals: usize) -> String {
    if decimals == 0 {
        return n.to_string();
    }
    let neg = n < 0;
    let abs = n.unsigned_abs();
    let scale = 10u64.pow(decimals as u32);
    let (int, frac) = (abs / scale, abs % scale);
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    if frac == 0 {
        s.push_str(&int.to_string());
    } else {
        let f = format!("{frac:0decimals$}");
        let f = f.trim_end_matches('0');
        if int != 0 {
            s.push_str(&int.to_string());
        }
        s.push('.');
        s.push_str(f);
    }
    s
}

struct Emitter<'a> {
    out: String,
    pl: &'a Placement,
    aff: [f64; 4],
    last_cmd: u8,
    /// Whether a number was just written (the next one needs a separator).
    sep: bool,
    last: (i64, i64),
}

impl Emitter<'_> {
    /// Potrace units to rounded integer user units.
    fn user(&self, px: f64, py: f64) -> (i64, i64) {
        let [tx, ty, sx, sy] = self.aff;
        let pow = 10f64.powi(self.pl.decimals as i32);
        let ux = self.pl.x + (tx + sx * px) * self.pl.kx;
        let uy = self.pl.y + (ty + sy * py) * self.pl.ky;
        ((ux * pow).round() as i64, (uy * pow).round() as i64)
    }

    /// One segment: `M` takes absolute numbers, `l` and `c` take every point relative to where
    /// the segment starts (the end of the previous one).
    fn command(&mut self, cmd: u8, pts: &[(f64, f64)]) {
        if cmd != self.last_cmd {
            self.out.push(cmd as char);
            self.sep = false;
        }
        self.last_cmd = cmd;
        let from = if cmd == b'M' { (0, 0) } else { self.last };
        for (px, py) in pts {
            let (ix, iy) = self.user(*px, *py);
            self.number(ix - from.0);
            self.number(iy - from.1);
            self.last = (ix, iy);
        }
    }

    /// A number, separated from the previous one only where the syntax needs it.
    fn number(&mut self, n: i64) {
        let s = fmt_fixed(n, self.pl.decimals);
        if self.sep && !s.starts_with('-') {
            self.out.push(' ');
        }
        self.out.push_str(&s);
        self.sep = true;
    }

    fn close(&mut self, start: (f64, f64)) {
        self.out.push('z');
        self.last_cmd = b'z';
        self.sep = false;
        self.last = self.user(start.0, start.1);
    }
}

/// Re-emits potrace's path (M, L, C, Z in either case) as one relative path in the target box.
/// Every number is rounded once as an absolute position and differenced, so rounding never
/// accumulates along a long path.
fn convert_path(d: &str, aff: [f64; 4], pl: &Placement) -> SumiResult<Traced> {
    let mut t = Tok {
        s: d.as_bytes(),
        i: 0,
    };
    let mut em = Emitter {
        out: String::with_capacity(d.len()),
        pl,
        aff,
        last_cmd: 0,
        sep: false,
        last: (0, 0),
    };
    let mut cur = (0.0f64, 0.0f64);
    let mut start = cur;
    let (mut subpaths, mut nodes) = (0usize, 0usize);
    let mut open = false;
    while !t.done() {
        let c = t
            .command()
            .ok_or_else(|| bad_output("path data does not start with a command"))?;
        let upper = c.to_ascii_uppercase();
        let rel = c.is_ascii_lowercase();
        if upper == b'Z' {
            if !open {
                return Err(bad_output("z without a subpath"));
            }
            em.close(start);
            cur = start;
            open = false;
            continue;
        }
        let per = match upper {
            b'M' | b'L' => 1,
            b'C' => 3,
            other => {
                return Err(bad_output(format!("path command '{}'", other as char)));
            }
        };
        let mut first = true;
        while first || t.more_numbers() {
            let mut pts = [(0.0, 0.0); 3];
            for p in pts.iter_mut().take(per) {
                let (Some(a), Some(b)) = (t.number(), t.number()) else {
                    return Err(bad_output("a coordinate is missing or malformed"));
                };
                *p = if rel { (cur.0 + a, cur.1 + b) } else { (a, b) };
            }
            let pts = &pts[..per];
            match upper {
                b'M' if first => {
                    start = pts[0];
                    subpaths += 1;
                    open = true;
                    em.last_cmd = 0;
                    em.command(b'M', pts);
                    em.last_cmd = 0;
                }
                // Pairs after the first of a moveto are implicit linetos.
                b'M' | b'L' => {
                    if !open {
                        return Err(bad_output("a segment before any moveto"));
                    }
                    em.command(b'l', pts);
                    nodes += 1;
                }
                _ => {
                    if !open {
                        return Err(bad_output("a segment before any moveto"));
                    }
                    em.command(b'c', pts);
                    nodes += 1;
                }
            }
            cur = pts[per - 1];
            first = false;
            if em.out.len() > MAX_PATH_BYTES {
                return Err(SumiError::resource(format!(
                    "the traced path is larger than {} MiB",
                    MAX_PATH_BYTES >> 20
                ))
                .with_hint("Raise turdsize, use a lower threshold or scale the image down."));
            }
        }
    }
    if subpaths == 0 {
        return Err(bad_output("the path is empty"));
    }
    Ok(Traced {
        d: em.out,
        subpaths,
        nodes,
    })
}

/// Takes the single `<path d>` and its group's transform out of potrace's SVG; everything else
/// in the answer (metadata, attributes, other elements) is dropped unread.
/// None when potrace traced nothing (every shape was below turdsize): it answers `d=""`.
fn extract(svg: &[u8], width: u32, height: u32, pl: &Placement) -> SumiResult<Option<Traced>> {
    let text = std::str::from_utf8(svg).map_err(|_| bad_output("not UTF-8"))?;
    let doc = roxmltree::Document::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 1000,
        },
    )
    .map_err(bad_output)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(bad_output("the root is not <svg>"));
    }
    let vb: Vec<f64> = root
        .attribute("viewBox")
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|v| v.parse().ok())
        .collect();
    if vb.len() != 4
        || vb[0] != 0.0
        || vb[1] != 0.0
        || (vb[2] - width as f64).abs() > 0.01
        || (vb[3] - height as f64).abs() > 0.01
    {
        return Err(bad_output(format!(
            "its viewBox is not the {width}x{height} bitmap"
        )));
    }
    let paths: Vec<_> = doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "path")
        .collect();
    if paths.is_empty() {
        return Ok(None);
    }
    let [path] = paths.as_slice() else {
        return Err(bad_output(format!("{} paths, expected 1", paths.len())));
    };
    let d = path
        .attribute("d")
        .ok_or_else(|| bad_output("a path without d"))?;
    if d.trim().is_empty() {
        return Ok(None);
    }
    let aff = path
        .parent_element()
        .and_then(|g| g.attribute("transform"))
        .and_then(parse_transform)
        .ok_or_else(|| bad_output("the path group's transform is not translate(..) scale(..)"))?;
    let [tx, ty, sx, sy] = aff;
    if sx <= 0.0
        || sy >= 0.0
        || (sx + sy).abs() > 1e-9
        || tx != 0.0
        || (ty - height as f64).abs() > 0.01
    {
        return Err(bad_output("the transform does not map the bitmap upright"));
    }
    convert_path(d, aff, pl).map(Some)
}

// ---------------------------------------------------------------------- the command

pub(crate) fn trace(
    b: &mut InkscapeBackend,
    params: &Value,
    ctx: &CallContext,
) -> SumiResult<Value> {
    let o = parse_opts(params)?;
    let text = b.doc()?.text.clone();
    let doc = svgdoc::parse(&text)?;

    // The parent and the ids are checked before any work is done.
    let parent = match &o.parent {
        None => doc.root_element(),
        Some(id) => doc
            .descendants()
            .find(|n| n.is_element() && n.attribute("id") == Some(id.as_str()))
            .ok_or_else(|| {
                SumiError::not_found(format!("no element with id '{id}' to put the trace in"))
            })?,
    };
    if parent.tag_name().namespace() != Some(SVG_NS)
        || !["svg", "g", "a", "symbol"].contains(&parent.tag_name().name())
    {
        return Err(SumiError::validation(format!(
            "parent '{}' is <{}>; use an <svg>, <g>, <a> or <symbol>",
            o.parent.as_deref().unwrap_or("(root)"),
            parent.tag_name().name()
        )));
    }
    let used = svgdoc::all_ids(&doc);
    let names = |base: &str| -> Vec<String> {
        if o.levels.len() == 1 {
            vec![base.to_string()]
        } else {
            (1..=o.levels.len())
                .map(|i| format!("{base}-{i}"))
                .collect()
        }
    };
    let ids = match &o.id {
        Some(base) => {
            let ids = names(base);
            if let Some(dup) = ids.iter().find(|i| used.contains(*i)) {
                return Err(SumiError::validation(format!(
                    "duplicate id '{dup}': an element with that id is already in the document"
                ))
                .with_hint("Pick another id, or leave id out to get a free one.")
                .with_detail("duplicate_ids", json!([dup])));
            }
            ids
        }
        None => (1..)
            .map(|n| {
                if n == 1 {
                    "trace".to_string()
                } else {
                    format!("trace{n}")
                }
            })
            .map(|base| names(&base))
            .find(|ids| ids.iter().all(|i| !used.contains(i)))
            .expect("unbounded"),
    };

    let potrace = locate(&b.env.potrace_binary)?;
    let ink = decode(&o.path, o.alpha_source, o.linear)?;

    // Placement: pixels to the box in the parent's user units.
    let (iw, ih) = (ink.width as f64, ink.height as f64);
    let (bw, bh) = match (o.width, o.height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, w * ih / iw),
        (None, Some(h)) => (h * iw / ih, h),
        (None, None) => (iw, ih),
    };
    let (kx, ky) = (bw / iw, bh / ih);
    // Coordinates to 1/20 of an image pixel: finer only adds bytes.
    let decimals = (-(0.05 * kx.min(ky)).log10()).ceil().max(0.0) as usize;
    let pl = Placement {
        kx,
        ky,
        x: o.x,
        y: o.y,
        decimals: decimals.min(9),
    };

    let _ = std::fs::create_dir_all(&ctx.scratch_dir);
    let cwd = if ctx.scratch_dir.is_dir() {
        ctx.scratch_dir.clone()
    } else {
        PathBuf::from("/")
    };
    let mut until = Instant::now() + b.env.op_timeout.min(MAX_TIME);
    if let Some(d) = ctx.deadline {
        until = until.min(d);
    }
    let pp = Params {
        turdsize: o.turdsize,
        alphamax: o.alphamax,
        opttolerance: o.opttolerance,
        optimize: o.optimize,
    };

    // (level index, ink pixels, traced path)
    let total = (ink.width as u64 * ink.height as u64) as f64;
    let mut done: Vec<(usize, u64, Traced)> = Vec::new();
    let mut skipped = Vec::new();
    for (i, l) in o.levels.iter().enumerate() {
        let (bits, count) = bitmap(&ink, l.threshold, o.invert);
        if count == 0 {
            skipped.push(json!({"threshold": l.threshold, "reason": "no ink at this threshold"}));
            continue;
        }
        let svg = potrace.run(&pp, bits, until, &cwd)?;
        match extract(&svg, ink.width, ink.height, &pl)? {
            Some(traced) => done.push((i, count, traced)),
            None => skipped.push(json!({"threshold": l.threshold,
                "reason": "every shape at this threshold is smaller than turdsize"})),
        }
    }
    if done.is_empty() {
        let lo = ink.value.iter().min().copied().unwrap_or(0);
        let hi = ink.value.iter().max().copied().unwrap_or(0);
        return Err(SumiError::validation(
            "there is no ink to trace at the requested threshold",
        )
        .with_detail("skipped", json!(skipped))
        .with_hint(if skipped.iter().any(|v| v["reason"].as_str().is_some_and(|r| r.contains("turdsize"))) {
            "Every shape is smaller than turdsize: lower turdsize."
        } else if o.invert {
            "With invert, ink is the light pixels: lower the threshold, or drop invert."
        } else {
            "Raise the threshold (ink is darker than it), or set invert to trace light pixels or source to alpha to trace opacity."
        })
        .with_detail(
            "image_value_range",
            json!({"min": lo as f64 / 255.0, "max": hi as f64 / 255.0,
                   "note": "0 is black (or opaque with source alpha), 1 is white (or transparent)"}),
        ));
    }
    // Largest ink area first (it is the bottom of the stack).
    done.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

    let n = done.len();
    let mut items = Vec::new();
    let mut elements = Vec::new();
    for (rank, (i, count, t)) in done.iter().enumerate() {
        let l = &o.levels[*i];
        let (hex, calpha) = l.color.clone().unwrap_or_else(|| o.color.clone());
        let step = 1.0 / (n - rank) as f64;
        let opacity = (l
            .opacity
            .unwrap_or(if o.levels.len() > 1 { step } else { 1.0 })
            * calpha)
            .clamp(0.0, 1.0);
        let opacity = (opacity * 1e4).round() / 1e4;
        let id = &ids[*i];
        let mut el = format!(
            "<path id=\"{}\" d=\"{}\" fill=\"{}\"",
            sanitize::xml_escape(id),
            t.d,
            hex
        );
        if opacity < 1.0 {
            el.push_str(&format!(" fill-opacity=\"{opacity}\""));
        }
        el.push_str("/>");
        elements.push(el);
        items.push(json!({
            "id": id,
            "threshold": l.threshold,
            "fill": hex,
            "opacity": opacity,
            "coverage": (*count as f64 / total * 1e4).round() / 1e4,
            "subpaths": t.subpaths,
            "nodes": t.nodes,
            "bytes": t.d.len(),
        }));
    }

    let new_text = insert_children(&text, &doc, parent, &elements)?;
    drop(doc);
    let ids_out: Vec<String> = items
        .iter()
        .filter_map(|v| v["id"].as_str().map(str::to_string))
        .collect();
    b.commit_text(new_text, false)?;
    let mut image = json!({"width": ink.width, "height": ink.height, "tones": tones(&ink)});
    if let Some(b) = ink.blend {
        image["alpha_blend"] = json!(b);
    }
    Ok(json!({
        "ids": ids_out,
        "items": items,
        "skipped": skipped,
        "box": {"x": o.x, "y": o.y, "width": bw, "height": bh},
        "image": image,
        "potrace": potrace.version,
    }))
}

/// Appends `elements` (each one line) as the last children of `parent`, in the document's own
/// namespace spelling.
fn insert_children(
    text: &str,
    _doc: &roxmltree::Document,
    parent: roxmltree::Node,
    elements: &[String],
) -> SumiResult<String> {
    let default_svg = parent.lookup_namespace_uri(None) == Some(SVG_NS);
    let prefix = if default_svg {
        None
    } else {
        parent.lookup_prefix(SVG_NS).map(str::to_string)
    };
    let adapt = |el: &str| -> String {
        match (&prefix, default_svg) {
            (_, true) => el.to_string(),
            (Some(p), _) => el.replacen("<path", &format!("<{p}:path"), 1),
            (None, false) => el.replacen("<path", &format!("<path xmlns=\"{SVG_NS}\""), 1),
        }
    };
    let range = parent.range();
    let slice = &text[range.clone()];
    let line_start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let lead = &text[line_start..range.start];
    let indent = if lead.chars().all(char::is_whitespace) {
        lead
    } else {
        ""
    };
    let child_indent = format!("{indent}  ");
    let body: String = elements
        .iter()
        .map(|e| format!("\n{child_indent}{}", adapt(e)))
        .collect();
    if !parent.has_children() && slice.ends_with("/>") {
        let tag_end = slice[1..]
            .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .map_or(slice.len(), |i| i + 1);
        let qname = &slice[1..tag_end];
        let head = slice[..slice.len() - 2].trim_end();
        let rebuilt = format!("{head}>{body}\n{indent}</{qname}>");
        let mut out = String::with_capacity(text.len() + rebuilt.len());
        out.push_str(&text[..range.start]);
        out.push_str(&rebuilt);
        out.push_str(&text[range.end..]);
        return Ok(out);
    }
    let close = slice
        .rfind("</")
        .map(|i| range.start + i)
        .ok_or_else(|| SumiError::internal("parent element has no closing tag"))?;
    let at = text[..close].trim_end_matches(char::is_whitespace).len();
    let at = at.max(range.start);
    let mut out = String::with_capacity(text.len() + body.len());
    out.push_str(&text[..at]);
    out.push_str(&body);
    out.push_str(&text[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pl() -> Placement {
        Placement {
            kx: 1.0,
            ky: 1.0,
            x: 0.0,
            y: 0.0,
            decimals: 3,
        }
    }

    #[test]
    fn fixed_point_formatting() {
        assert_eq!(fmt_fixed(0, 3), "0");
        assert_eq!(fmt_fixed(1500, 3), "1.5");
        assert_eq!(fmt_fixed(-1500, 3), "-1.5");
        assert_eq!(fmt_fixed(-5, 3), "-.005");
        assert_eq!(fmt_fixed(12000, 3), "12");
        assert_eq!(fmt_fixed(7, 0), "7");
    }

    #[test]
    fn converts_potrace_path_into_target_box() {
        // A 10x10 image traced at 1/100 px: translate(0,10) scale(.01,-.01).
        let aff = [0.0, 10.0, 0.01, -0.01];
        let t = convert_path("M100 900 c0 -100 100 -100 100 0 l0 100 -100 0z", aff, &pl()).unwrap();
        assert_eq!(t.subpaths, 1);
        assert_eq!(t.nodes, 3);
        assert!(t.d.starts_with("M1 1c"), "{}", t.d);
        assert!(t.d.ends_with('z'));
    }

    #[test]
    fn scale_and_offset_apply() {
        let aff = [0.0, 10.0, 0.01, -0.01];
        let p = Placement {
            kx: 2.0,
            ky: 3.0,
            x: 5.0,
            y: 7.0,
            decimals: 3,
        };
        let t = convert_path("M0 1000 l1000 0", aff, &p).unwrap();
        // (0,1000) -> pixel (0,0) -> user (5,7); then +10px in x -> +20 user
        assert_eq!(t.d, "M5 7l20 0");
    }

    #[test]
    fn rounding_does_not_drift() {
        let aff = [0.0, 10.0, 0.0003, -0.0003];
        let mut d = String::from("M0 0");
        for _ in 0..1000 {
            d.push_str(" l1 0");
        }
        let p = Placement {
            kx: 1.0,
            ky: 1.0,
            x: 0.0,
            y: 0.0,
            decimals: 3,
        };
        let t = convert_path(&d, aff, &p).unwrap();
        // 1000 steps of 0.0003 px sum to 0.3, not 1000 * round(0.0003) = 0.
        let sum: f64 =
            t.d.split(['l', ' ', 'M'])
                .filter_map(|s| s.parse::<f64>().ok())
                .step_by(2)
                .skip(1)
                .sum();
        assert!((sum - 0.3).abs() < 0.0006, "{sum}");
    }

    #[test]
    fn only_known_commands_pass() {
        let aff = [0.0, 10.0, 0.01, -0.01];
        for bad in [
            "M0 0 A1 1 0 0 1 2 2",
            "M0 0 q1 1 2 2",
            "M0 0 l1 1 <script>",
            "M0 0 l1",
            "l1 1",
            "M0 0 l1 1 \" onload=\"x",
            "M1e999 0",
            "",
            "z",
        ] {
            assert!(convert_path(bad, aff, &pl()).is_err(), "{bad}");
        }
    }

    #[test]
    fn transform_parser_is_strict() {
        assert_eq!(
            parse_transform("translate(0.000000,30.000000) scale(0.010000,-0.010000)"),
            Some([0.0, 30.0, 0.01, -0.01])
        );
        assert_eq!(parse_transform("translate(0,1) scale(1,1) rotate(3)"), None);
        assert_eq!(parse_transform("matrix(1 0 0 1 0 0)"), None);
        assert_eq!(parse_transform("translate(0,1) scale(nan,1)"), None);
    }

    #[test]
    fn bitmap_is_packed_msb_first() {
        let ink = Ink {
            width: 10,
            height: 2,
            value: [0, 255, 0, 255, 255, 255, 255, 255, 255, 0]
                .into_iter()
                .chain([255; 10])
                .collect(),
            blend: None,
        };
        let (b, n) = bitmap(&ink, 0.5, false);
        assert_eq!(&b[..8], b"P4\n10 2\n");
        assert_eq!(n, 3);
        assert_eq!(&b[8..], &[0b1010_0000, 0b0100_0000, 0, 0]);
        let (_, n) = bitmap(&ink, 0.5, true);
        assert_eq!(n, 17);
    }

    #[test]
    fn potrace_arguments_are_fixed() {
        let a = Potrace::args(&Params {
            turdsize: 4,
            alphamax: 0.8,
            opttolerance: 0.5,
            optimize: false,
        });
        assert_eq!(
            a.join(" "),
            "-b svg --flat -u 100 -t 4 -a 0.8000 -O 0.5000 -n -o -"
        );
    }
}

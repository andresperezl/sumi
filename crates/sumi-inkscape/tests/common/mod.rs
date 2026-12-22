#![allow(dead_code)]
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use sumi_core::runtime::RuntimeLayout;
use sumi_core::*;
use sumi_inkscape::InkscapeBackend;

/// A test that starts Inkscape is listed as ignored unless SUMI_HOST_TESTS is set; run on request without it, it fails.
pub fn require_hosts() {
    assert!(
        std::env::var_os("SUMI_HOST_TESTS").is_some(),
        "set SUMI_HOST_TESTS=1 (starts Inkscape)"
    );
}

pub struct Rig {
    pub dir: tempfile::TempDir,
    pub b: InkscapeBackend,
}

impl Rig {
    pub fn new() -> Rig {
        Rig::with_env(|_| {})
    }
    pub fn with_env(tweak: impl FnOnce(&mut BackendEnv)) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let runtime = RuntimeLayout::new(dir.path().join("rt"));
        let mut env = BackendEnv::new(runtime, "t");
        env.startup_timeout = Duration::from_secs(30);
        env.op_timeout = Duration::from_secs(60);
        std::fs::create_dir_all(&env.session_dir).unwrap();
        tweak(&mut env);
        Rig {
            b: InkscapeBackend::new(env),
            dir,
        }
    }
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    pub fn open_text(&mut self, name: &str, svg: &str) -> DocInfo {
        let p = self.path(name);
        std::fs::write(&p, svg).unwrap();
        self.b.open_document(&p).unwrap()
    }
    pub fn call(&mut self, cmd: &str, params: Value) -> SumiResult<Value> {
        let ctx = CallContext {
            session_dir: self.dir.path().to_path_buf(),
            scratch_dir: self.dir.path().to_path_buf(),
            in_script: false,
            deadline: None,
        };
        self.b.call(cmd, params, &ctx)
    }
    pub fn text(&mut self) -> String {
        self.b.svg().unwrap().text().to_string()
    }
    pub fn set_text(&mut self, t: &str) {
        self.b.svg().unwrap().replace_text(t.to_string()).unwrap();
    }
    pub fn preview(&mut self, name: &str, max: u32) -> (PathBuf, PreviewImage) {
        let p = self.path(name);
        let img = self
            .b
            .preview(&PreviewRequest {
                path: p.clone(),
                max_size: max,
                region: None,
                page: None,
                background: None,
                apart: false,
            })
            .unwrap();
        (p, img)
    }
    pub fn export(&mut self, name: &str, format: &str, options: Value) -> SumiResult<ExportResult> {
        self.b.export(&ExportRequest {
            path: self.path(name),
            format: format.into(),
            overwrite: true,
            options,
        })
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.b.shutdown();
    }
}

pub const SIMPLE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="800" height="600" viewBox="0 0 800 600"><rect id="bg" width="800" height="600" fill="#ffffff"/><rect id="a" x="100" y="100" width="300" height="200" fill="#ff0000" stroke="#000000" stroke-width="10"/><circle id="b" cx="400" cy="300" r="150" fill="#0000ff" opacity="0.7"/><text id="t" x="50" y="550" font-family="sans-serif" font-size="48">Hello sumi</text></svg>"##;

/// Decode a PNG (8-bit RGB/RGBA/gray) pixel with python's zlib; avoids a decoder dependency.
pub fn pixel(path: &Path, x: u32, y: u32) -> [u8; 4] {
    let script = r#"
import sys, zlib, struct
d = open(sys.argv[1], 'rb').read()
x, y = int(sys.argv[2]), int(sys.argv[3])
pos = 8; idat = b''; w = h = ct = 0
while pos < len(d):
    n, t = struct.unpack('>I4s', d[pos:pos+8]); body = d[pos+8:pos+8+n]; pos += 12 + n
    if t == b'IHDR': w, h, bd, ct = struct.unpack('>IIBB', body[:10])
    elif t == b'IDAT': idat += body
assert bd == 8, 'bit depth'
ch = {0: 1, 2: 3, 4: 2, 6: 4}[ct]
raw = zlib.decompress(idat); stride = w * ch
rows = []; prev = bytearray(stride); p = 0
for r in range(h):
    f = raw[p]; line = bytearray(raw[p+1:p+1+stride]); p += 1 + stride
    for i in range(stride):
        a = line[i-ch] if i >= ch else 0; b = prev[i]; c = prev[i-ch] if i >= ch else 0
        if f == 1: line[i] = (line[i] + a) & 255
        elif f == 2: line[i] = (line[i] + b) & 255
        elif f == 3: line[i] = (line[i] + ((a + b) >> 1)) & 255
        elif f == 4:
            pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
            pr = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
            line[i] = (line[i] + pr) & 255
    rows.append(line); prev = line
px = rows[y][x*ch:(x+1)*ch]
if ct == 6: out = list(px)
elif ct == 2: out = list(px) + [255]
elif ct == 4: out = [px[0], px[0], px[0], px[1]]
else: out = [px[0], px[0], px[0], 255]
print(*out)
"#;
    let out = std::process::Command::new("python3")
        .args(["-I", "-c", script])
        .arg(path)
        .arg(x.to_string())
        .arg(y.to_string())
        .output()
        .expect("python3");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Vec<u8> = String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .map(|s| s.parse().unwrap())
        .collect();
    [v[0], v[1], v[2], v[3]]
}

pub fn near(a: [u8; 4], b: [u8; 4], tol: i32) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(x, y)| (*x as i32 - *y as i32).abs() <= tol)
}

pub fn ids_of(v: &Value, key: &str) -> Vec<String> {
    v[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

pub fn item<'a>(v: &'a Value, id: &str) -> &'a Value {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap_or_else(|| panic!("no item {id} in {v}"))
}

pub fn leftover_inkscape(pids: &[u32]) -> Vec<u32> {
    pids.iter()
        .copied()
        .filter(|p| Path::new(&format!("/proc/{p}")).exists() && !is_zombie(*p))
        .collect()
}

fn is_zombie(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .map(|s| s.rsplit(") ").next().unwrap_or("").starts_with('Z'))
        .unwrap_or(true)
}

pub fn _unused() -> Value {
    json!(null)
}

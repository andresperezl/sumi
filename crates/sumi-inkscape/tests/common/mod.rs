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
    sumi_core::testing::require_private_home();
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
        sumi_core::testing::require_private_home();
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

/// One pixel of a PNG, as RGBA.
pub fn pixel(path: &Path, x: u32, y: u32) -> [u8; 4] {
    image::open(path).unwrap().to_rgba8().get_pixel(x, y).0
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
        .filter(|p| sumi_fake::running(*p))
        .collect()
}

pub fn _unused() -> Value {
    json!(null)
}

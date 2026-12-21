//! In-memory Backend for daemon, script-engine, CLI and MCP tests that must not start GIMP or
//! Inkscape. GIMP-kind mocks keep a list of layer names; Inkscape-kind mocks keep SVG text.
//!
//! Supported backend commands: `gimp.layer.new {name}` (NOT_FOUND-free; ALREADY_EXISTS on a
//! duplicate name), `gimp.layer.delete {layer}`, and any other `gimp.*` / `inkscape.*` command,
//! which returns `{"mock": true, "cmd": <name>, "params": <params>}` without changing state.
//! Previews and PNG exports write a fixed 2x2 PNG (top row red, bottom row blue).

use crate::backend::*;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use sumi_protocol::{SumiError, SumiResult};

pub const MOCK_PNG_2X2: [u8; 75] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 2, 8, 6, 0,
    0, 0, 114, 182, 13, 36, 0, 0, 0, 18, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 132,
    25, 160, 244, 127, 0, 67, 206, 7, 249, 250, 129, 74, 253, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66,
    96, 130,
];

/// Test knobs shared between a factory and every backend it creates.
#[derive(Debug, Default)]
pub struct MockControl {
    /// The next backend call (other than shutdown/is_alive/recover) fails with HOST_CRASHED
    /// and the mock reports itself dead until `recover`.
    /// Writing a checkpoint does not count.
    pub crash_next_call: bool,
    /// The next checkpoint kills the host.
    pub crash_next_checkpoint: bool,
    pub delay_recover_ms: u64,
    /// This many calls of `recover` fail first.
    pub fail_recover: u32,
    /// The next backend call sleeps this long first (keepalive and queueing tests), then resets.
    pub delay_next_call_ms: u64,
    /// Every backend call name, in order.
    pub calls: Vec<String>,
    /// What `weight` reports as the document's size.
    pub document_bytes: u64,
    /// The host dies between commands: the next `is_alive` finds it gone.
    pub die_unseen: bool,
}

#[derive(Clone, Default)]
pub struct MockFactory {
    pub control: Arc<Mutex<MockControl>>,
}

impl BackendFactory for MockFactory {
    fn create(&self, kind: BackendKind, _env: &BackendEnv) -> SumiResult<Box<dyn Backend>> {
        Ok(Box::new(MockBackend::new(kind, self.control.clone())))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct MockState {
    width: f64,
    height: f64,
    path: Option<PathBuf>,
    layers: Vec<String>,
    svg: Arc<str>,
}

pub struct MockBackend {
    kind: BackendKind,
    alive: bool,
    doc: Option<MockState>,
    generation: u64,
    snapshots: HashMap<SnapshotId, MockState>,
    control: Arc<Mutex<MockControl>>,
}

impl MockBackend {
    pub fn new(kind: BackendKind, control: Arc<Mutex<MockControl>>) -> Self {
        Self {
            kind,
            alive: false,
            doc: None,
            generation: 0,
            snapshots: HashMap::new(),
            control,
        }
    }

    fn enter(&mut self, name: &str) -> SumiResult<()> {
        let delay = {
            let mut c = self.control.lock().unwrap();
            std::mem::take(&mut c.delay_next_call_ms)
        };
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        let mut c = self.control.lock().unwrap();
        c.calls.push(name.to_string());
        let crash = if name == "checkpoint_write" {
            std::mem::take(&mut c.crash_next_checkpoint)
        } else {
            std::mem::take(&mut c.crash_next_call)
        };
        if crash {
            self.alive = false;
            self.doc = None;
            self.snapshots.clear();
            return Err(
                SumiError::host_crashed("mock host crashed").with_detail("recovered", json!(false))
            );
        }
        if !self.alive {
            return Err(SumiError::host_crashed("mock host is not running"));
        }
        Ok(())
    }

    fn doc(&self) -> SumiResult<&MockState> {
        self.doc
            .as_ref()
            .ok_or_else(|| SumiError::invalid_state("no document is open"))
    }

    fn doc_mut(&mut self) -> SumiResult<&mut MockState> {
        self.doc
            .as_mut()
            .ok_or_else(|| SumiError::invalid_state("no document is open"))
    }

    fn info_of(&self, d: &MockState) -> DocInfo {
        DocInfo {
            backend: self.kind,
            path: d.path.clone(),
            format: d
                .path
                .as_ref()
                .and_then(|p| p.extension())
                .map(|e| e.to_string_lossy().to_lowercase()),
            width: d.width,
            height: d.height,
            units: "px".into(),
            resolution: (self.kind == BackendKind::Gimp).then_some(72.0),
            items: match self.kind {
                BackendKind::Gimp => d.layers.len() as u64,
                BackendKind::Inkscape => d.svg.matches('<').count().saturating_sub(1) as u64,
            },
            extra: Value::Null,
            warnings: Vec::new(),
        }
    }

    fn empty_svg(w: f64, h: f64) -> Arc<str> {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}"></svg>"#)
            .into()
    }

    fn serialize(&self, d: &MockState) -> Vec<u8> {
        match self.kind {
            BackendKind::Inkscape => d.svg.as_bytes().to_vec(),
            BackendKind::Gimp => serde_json::to_vec(&json!({"mock_xcf": true, "width": d.width, "height": d.height, "layers": d.layers})).unwrap(),
        }
    }

    fn load(&self, path: &Path) -> SumiResult<MockState> {
        let bytes = std::fs::read(path)
            .map_err(|e| SumiError::not_found(format!("{}: {e}", path.display())))?;
        Ok(match self.kind {
            BackendKind::Inkscape => {
                let text = String::from_utf8(bytes).map_err(|e| SumiError::host(e.to_string()))?;
                MockState {
                    width: 100.0,
                    height: 100.0,
                    path: Some(path.into()),
                    layers: vec![],
                    svg: text.into(),
                }
            }
            BackendKind::Gimp => {
                let v: Value = serde_json::from_slice(&bytes).unwrap_or(json!({}));
                MockState {
                    width: v["width"].as_f64().unwrap_or(2.0),
                    height: v["height"].as_f64().unwrap_or(2.0),
                    path: Some(path.into()),
                    layers: v["layers"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|s| s.as_str().map(String::from))
                                .collect()
                        })
                        .unwrap_or_else(|| vec!["Background".into()]),
                    svg: "".into(),
                }
            }
        })
    }
}

impl Backend for MockBackend {
    fn kind(&self) -> BackendKind {
        self.kind
    }
    fn host_info(&self) -> HostInfo {
        HostInfo {
            binary: "/mock".into(),
            version: Some("mock".into()),
            pid: self.alive.then_some(std::process::id()),
        }
    }
    fn start(&mut self) -> SumiResult<()> {
        self.alive = true;
        Ok(())
    }
    fn shutdown(&mut self) -> SumiResult<()> {
        self.alive = false;
        self.doc = None;
        self.snapshots.clear();
        Ok(())
    }
    fn is_alive(&mut self) -> bool {
        if std::mem::take(&mut self.control.lock().unwrap().die_unseen) {
            self.alive = false;
            self.doc = None;
            self.snapshots.clear();
        }
        self.alive
    }
    fn recover(&mut self, checkpoint: Option<&Path>) -> SumiResult<Option<DocInfo>> {
        let delay = self.control.lock().unwrap().delay_recover_ms;
        std::thread::sleep(std::time::Duration::from_millis(delay));
        {
            let mut c = self.control.lock().unwrap();
            if c.fail_recover > 0 {
                c.fail_recover -= 1;
                return Err(SumiError::host_crashed("mock host died again"));
            }
        }
        self.alive = true;
        self.snapshots.clear();
        match checkpoint {
            Some(p) => {
                let d = self.load(p)?;
                let info = self.info_of(&d);
                self.doc = Some(d);
                self.generation += 1;
                Ok(Some(info))
            }
            None => Ok(None),
        }
    }
    fn new_document(&mut self, req: &NewDocument) -> SumiResult<DocInfo> {
        self.enter("new_document")?;
        let d = MockState {
            width: req.width,
            height: req.height,
            path: None,
            layers: if self.kind == BackendKind::Gimp {
                vec!["Background".into()]
            } else {
                vec![]
            },
            svg: Self::empty_svg(req.width, req.height),
        };
        let info = self.info_of(&d);
        self.doc = Some(d);
        self.generation += 1;
        Ok(info)
    }
    fn open_document(&mut self, path: &Path) -> SumiResult<DocInfo> {
        self.enter("open_document")?;
        let d = self.load(path)?;
        let info = self.info_of(&d);
        self.doc = Some(d);
        self.generation += 1;
        Ok(info)
    }
    fn doc_info(&mut self) -> SumiResult<DocInfo> {
        self.enter("doc_info")?;
        let d = self.doc()?.clone();
        Ok(self.info_of(&d))
    }
    fn save_document(&mut self, path: &Path) -> SumiResult<SaveResult> {
        self.enter("save_document")?;
        let bytes = self.serialize(self.doc()?);
        std::fs::write(path, &bytes)?;
        self.doc_mut()?.path = Some(path.into());
        Ok(SaveResult {
            path: path.into(),
            bytes: bytes.len() as u64,
        })
    }
    fn export(&mut self, req: &ExportRequest) -> SumiResult<ExportResult> {
        self.enter("export")?;
        let bytes = if req.format == "png" {
            MOCK_PNG_2X2.to_vec()
        } else {
            self.serialize(self.doc()?)
        };
        std::fs::write(&req.path, &bytes)?;
        let png = req.format == "png";
        Ok(ExportResult {
            path: req.path.clone(),
            bytes: bytes.len() as u64,
            bytes_before: None,
            location: None,
            width: png.then_some(2),
            height: png.then_some(2),
            warnings: Vec::new(),
        })
    }
    fn preview(&mut self, req: &PreviewRequest) -> SumiResult<PreviewImage> {
        self.enter("preview")?;
        self.doc()?;
        std::fs::write(&req.path, MOCK_PNG_2X2)?;
        Ok(PreviewImage {
            path: req.path.clone(),
            width: 2,
            height: 2,
            warnings: Vec::new(),
        })
    }
    fn inspect(&mut self, _params: &Value) -> SumiResult<Value> {
        self.enter("inspect")?;
        let d = self.doc()?;
        Ok(match self.kind {
            BackendKind::Gimp => {
                json!({"width": d.width, "height": d.height, "layers": d.layers.iter().map(|n| json!({"name": n})).collect::<Vec<_>>()})
            }
            BackendKind::Inkscape => {
                json!({"width": d.width, "height": d.height, "bytes": d.svg.len()})
            }
        })
    }
    fn snapshot_take(&mut self, id: SnapshotId) -> SumiResult<()> {
        self.enter("snapshot_take")?;
        let d = self.doc()?.clone();
        self.snapshots.insert(id, d);
        Ok(())
    }
    fn snapshot_restore(&mut self, id: SnapshotId) -> SumiResult<DocInfo> {
        self.enter("snapshot_restore")?;
        let d = self
            .snapshots
            .get(&id)
            .cloned()
            .ok_or_else(|| SumiError::not_found(format!("snapshot {}", id.0)))?;
        let info = self.info_of(&d);
        self.doc = Some(d);
        self.generation += 1;
        Ok(info)
    }
    fn snapshot_drop(&mut self, id: SnapshotId) -> SumiResult<()> {
        self.enter("snapshot_drop")?;
        self.snapshots.remove(&id);
        Ok(())
    }
    fn snapshot_write(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        self.enter("snapshot_write")?;
        let d = self
            .snapshots
            .get(&id)
            .ok_or_else(|| SumiError::not_found(format!("snapshot {}", id.0)))?;
        Ok(std::fs::write(path, self.serialize(d))?)
    }
    fn snapshot_load(&mut self, id: SnapshotId, path: &Path) -> SumiResult<()> {
        self.enter("snapshot_load")?;
        let d = self.load(path)?;
        self.snapshots.insert(id, d);
        Ok(())
    }
    fn set_document_path(&mut self, path: Option<PathBuf>) {
        if let Some(d) = self.doc.as_mut() {
            d.path = path;
        }
    }
    fn weight(&mut self) -> SumiResult<DocWeight> {
        let (width, height) = self
            .doc
            .as_ref()
            .map_or((0.0, 0.0), |d| (d.width, d.height));
        Ok(DocWeight {
            document_bytes: self.control.lock().unwrap().document_bytes,
            width,
            height,
            ..DocWeight::default()
        })
    }
    fn checkpoint_write(&mut self, path: &Path) -> SumiResult<()> {
        self.enter("checkpoint_write")?;
        let bytes = self.serialize(self.doc()?);
        std::fs::write(path, bytes)?;
        Ok(())
    }
    fn call(&mut self, cmd: &str, params: Value, _ctx: &CallContext) -> SumiResult<Value> {
        self.enter(cmd)?;
        if !cmd.starts_with(self.kind.command_prefix()) {
            return Err(SumiError::unsupported(format!(
                "{cmd} is not a {} command",
                self.kind.as_str()
            )));
        }
        match cmd {
            "gimp.layer.new" => {
                let name = params["name"].as_str().unwrap_or("Layer").to_string();
                let d = self.doc_mut()?;
                if d.layers.contains(&name) {
                    return Err(SumiError::already_exists(format!("layer '{name}' exists")));
                }
                d.layers.insert(0, name.clone());
                Ok(json!({"layer": name}))
            }
            "gimp.layer.delete" => {
                let name = params["layer"].as_str().unwrap_or_default().to_string();
                let d = self.doc_mut()?;
                let i = d
                    .layers
                    .iter()
                    .position(|l| *l == name)
                    .ok_or_else(|| SumiError::not_found(format!("layer '{name}'")))?;
                d.layers.remove(i);
                Ok(json!({"deleted": name}))
            }
            "gimp.pdb.run" if params["procedure"] == "gimp-image-get-width" => {
                Ok(json!({"values": [4], "_mutated": false}))
            }
            _ => Ok(json!({"mock": true, "cmd": cmd, "params": params})),
        }
    }
    fn svg(&mut self) -> Option<&mut dyn SvgDocument> {
        if self.kind == BackendKind::Inkscape && self.doc.is_some() {
            Some(self)
        } else {
            None
        }
    }
}

impl SvgDocument for MockBackend {
    fn generation(&self) -> u64 {
        self.generation
    }
    fn text(&self) -> Arc<str> {
        self.doc
            .as_ref()
            .map(|d| d.svg.clone())
            .unwrap_or_else(|| "".into())
    }
    fn replace_text(&mut self, text: String) -> SumiResult<u64> {
        if !text.contains("<svg") {
            return Err(SumiError::validation("document text has no <svg> root"));
        }
        self.doc_mut()?.svg = text.into();
        self.generation += 1;
        Ok(self.generation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> CallContext {
        CallContext {
            session_dir: "/tmp".into(),
            scratch_dir: "/tmp".into(),
            in_script: false,
            deadline: None,
        }
    }

    #[test]
    fn snapshot_restore_is_exact() {
        let f = MockFactory::default();
        let env = BackendEnv::new(crate::runtime::RuntimeLayout::new("/tmp/x"), "t");
        let mut b = f.create(BackendKind::Gimp, &env).unwrap();
        b.start().unwrap();
        b.new_document(&NewDocument {
            width: 4.0,
            height: 4.0,
            background: None,
            resolution: None,
            mode: None,
            units: None,
        })
        .unwrap();
        b.snapshot_take(SnapshotId(1)).unwrap();
        b.call("gimp.layer.new", json!({"name": "a"}), &ctx())
            .unwrap();
        assert_eq!(b.doc_info().unwrap().items, 2);
        b.snapshot_restore(SnapshotId(1)).unwrap();
        assert_eq!(b.doc_info().unwrap().items, 1);
    }

    #[test]
    fn crash_knob() {
        let f = MockFactory::default();
        let env = BackendEnv::new(crate::runtime::RuntimeLayout::new("/tmp/x"), "t");
        let mut b = f.create(BackendKind::Inkscape, &env).unwrap();
        b.start().unwrap();
        b.new_document(&NewDocument {
            width: 4.0,
            height: 4.0,
            background: None,
            resolution: None,
            mode: None,
            units: None,
        })
        .unwrap();
        f.control.lock().unwrap().crash_next_call = true;
        assert_eq!(
            b.doc_info().unwrap_err().code,
            sumi_protocol::ErrorCode::HostCrashed
        );
        assert!(!b.is_alive());
        assert!(b.svg().is_none());
    }
}

//! A pretended gimp-console: the bridge protocol of `sumi_bridge/server.py`, with a document that is a
//! width and a height. `mode` is `ok`, `exit`, `hang`, `load_errors` or `badproto`.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::exit;

const OPS: &[&str] = &[
    "_ping",
    "_doc.new",
    "_doc.open",
    "_doc.info",
    "_doc.save",
    "_snapshot.take",
    "_snapshot.restore",
    "_snapshot.drop",
    "_doc.weight",
    "_shutdown",
    "_debug.sleep",
    "_debug.fail",
    "_debug.die",
    "_debug.spawn",
    "_debug.profile",
    "gimp.layer.new",
];

struct Fail(String, String, Option<Value>);

#[derive(Default)]
struct State {
    doc: bool,
    w: f64,
    h: f64,
    path: Option<String>,
    snaps: HashMap<String, (f64, f64)>,
}

impl State {
    fn info(&self) -> Result<Value, Fail> {
        if !self.doc {
            return Err(Fail(
                "INVALID_STATE".into(),
                "no document is open".into(),
                None,
            ));
        }
        Ok(
            json!({"backend": "gimp", "path": self.path, "format": null, "width": self.w,
            "height": self.h, "units": "px", "resolution": 72.0, "items": 1}),
        )
    }
}

fn num(p: &Value, key: &str) -> f64 {
    p[key].as_f64().unwrap_or(0.0)
}

fn text(p: &Value, key: &str) -> String {
    p[key].as_str().unwrap_or_default().to_string()
}

fn handle(op: &str, p: &Value, st: &mut State, prof: &Path) -> Result<Value, Fail> {
    match op {
        "_ping" => Ok(json!({"gimp_version": "3.2.8"})),
        "_doc.new" => {
            *st = State {
                doc: true,
                w: num(p, "width"),
                h: num(p, "height"),
                snaps: std::mem::take(&mut st.snaps),
                path: None,
            };
            st.info()
        }
        "_doc.open" => {
            let path = text(p, "path");
            let body = std::fs::read_to_string(&path).unwrap_or_default();
            let mut words = body.split_whitespace().skip(1);
            let mut next = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0.0);
            (st.doc, st.w, st.h, st.path) = (true, next(), next(), Some(path));
            st.info()
        }
        "_doc.info" => st.info(),
        "_doc.save" => {
            st.info()?;
            let path = text(p, "path");
            let _ = std::fs::write(&path, format!("FAKEXCF {} {}", st.w, st.h));
            st.path = Some(path.clone());
            Ok(json!({"path": path, "bytes": 10}))
        }
        "_snapshot.take" => {
            st.info()?;
            st.snaps.insert(text(p, "id"), (st.w, st.h));
            Ok(json!({}))
        }
        "_snapshot.restore" => {
            let id = text(p, "id");
            let Some(&(w, h)) = st.snaps.get(&id) else {
                return Err(Fail(
                    "NOT_FOUND".into(),
                    format!("snapshot {id} does not exist"),
                    None,
                ));
            };
            (st.w, st.h) = (w, h);
            st.info()
        }
        "_snapshot.drop" => {
            st.snaps.remove(&text(p, "id"));
            Ok(json!({}))
        }
        "_debug.sleep" => {
            std::thread::sleep(std::time::Duration::from_millis(num(p, "ms") as u64));
            Ok(json!({}))
        }
        "_debug.fail" => Err(Fail(
            text(p, "code"),
            "asked to fail".into(),
            Some(json!({"why": "test"})),
        )),
        "_debug.die" => exit(9),
        "_debug.spawn" => Ok(json!({"pid": super::sleep_in_background(600)})),
        "_debug.profile" => {
            let mut files: Vec<String> = std::fs::read_dir(prof)
                .map(|d| {
                    d.flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            files.sort();
            Ok(json!({"files": files}))
        }
        "gimp.layer.new" => Ok(json!({"layer": text(p, "name")})),
        _ => Err(Fail("UNKNOWN_COMMAND".into(), op.into(), None)),
    }
}

#[cfg(unix)]
fn connect(address: &str) -> std::os::unix::net::UnixStream {
    std::os::unix::net::UnixStream::connect(address).unwrap()
}

#[cfg(windows)]
fn connect(address: &str) -> std::fs::File {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(address)
        .unwrap()
}

pub fn run(mode: &str) -> ! {
    let prof = std::path::PathBuf::from(std::env::var("GIMP3_DIRECTORY").unwrap());
    let had_seed = prof.join("pluginrc").exists();
    let log = std::env::current_exe()
        .unwrap()
        .with_file_name("launches.log");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap();
    let shown = if had_seed { "True" } else { "False" };
    let _ = writeln!(f, "launch {} pluginrc={shown}", prof.display());
    match mode {
        "exit" => exit(3),
        "hang" => std::thread::sleep(std::time::Duration::from_secs(600)),
        _ => {}
    }
    let _ = std::fs::create_dir_all(prof.join("tmp"));
    let _ = std::fs::write(prof.join("fake.pids"), format!("{}\n", std::process::id()));
    let _ = std::fs::File::create(prof.join("stale.lock"));
    if !had_seed {
        let _ = std::fs::write(prof.join("pluginrc"), "warm");
    }

    let conn = connect(&std::env::var("SUMI_BRIDGE_SOCK").unwrap());
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut conn = conn;
    let mut hello = json!({"bridge": "sumi-gimp", "protocol": 1, "gimp_version": "3.2.8",
        "python_version": "3", "ops": OPS});
    if mode == "load_errors" {
        hello["load_errors"] = json!({"ops_text": "Traceback: boom"});
    }
    if mode == "badproto" {
        hello["protocol"] = json!(99);
    }
    let send = |c: &mut dyn Write, v: &Value| {
        let _ = writeln!(c, "{v}");
        let _ = c.flush();
    };
    send(&mut conn, &hello);
    let mut st = State::default();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let req: Value = serde_json::from_str(&line).unwrap();
        let op = req["op"].as_str().unwrap_or_default();
        let out = match handle(op, &req["params"], &mut st, &prof) {
            Ok(result) => json!({"id": req["id"], "ok": true, "result": result}),
            Err(Fail(code, message, details)) => json!({"id": req["id"], "ok": false,
                "error": {"code": code, "message": message, "details": details}}),
        };
        send(&mut conn, &out);
        if op == "_shutdown" {
            break;
        }
    }
    exit(0)
}

//! Acceptance tests against the real gimp-console. Run with:
//! `SUMI_HOST_TESTS=1 cargo test -p sumi-gimp -- --test-threads=1`

mod common;

use common::*;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};
use sumi_core::*;
use sumi_gimp::GimpBackend;

/// A test that starts GIMP is listed as ignored unless SUMI_HOST_TESTS is set; run on request without it, it fails.
fn require_hosts() {
    assert!(
        std::env::var_os("SUMI_HOST_TESTS").is_some_and(|v| v == "1"),
        "set SUMI_HOST_TESTS=1 (starts GIMP)"
    );
    sumi_core::testing::require_private_home();
}

fn gimp_binary() -> std::path::PathBuf {
    sumi_core::default_binary("SUMI_GIMP_BINARY")
}

struct Rt {
    dir: tempfile::TempDir,
}

impl Rt {
    fn new() -> Self {
        sumi_core::testing::require_private_home();
        Rt {
            dir: tempfile::Builder::new()
                .prefix("sumi-gimp-d-")
                .tempdir()
                .unwrap(),
        }
    }
    fn env(&self, session: &str) -> BackendEnv {
        env_for(self.dir.path(), session, &gimp_binary())
    }
    fn backend(&self, session: &str) -> (GimpBackend, BackendEnv) {
        let env = self.env(session);
        (GimpBackend::new(env.clone()), env)
    }
}

/// Whether the bridge in this checkout implements an internal op: the backend answers UNSUPPORTED without a round trip when the hello lacks it.
fn bridge_has(b: &mut GimpBackend, _env: &BackendEnv, op: &str) -> bool {
    let scratch = tempfile::tempdir().unwrap();
    let p = scratch.path().join("probe.xcf");
    let _ = b.new_document(&new_doc(4.0, 4.0));
    let unsupported = |e: SumiError| e.code == ErrorCode::Unsupported;
    let missing = match op {
        "_doc.open" => b.open_document(&p).err().is_some_and(unsupported),
        "_doc.save" => b.save_document(&p).err().is_some_and(unsupported),
        "_doc.export" => b
            .export(&ExportRequest {
                path: scratch.path().join("probe.png"),
                format: "png".into(),
                overwrite: true,
                options: json!({}),
            })
            .err()
            .is_some_and(unsupported),
        "_doc.preview" => b
            .preview(&PreviewRequest {
                path: scratch.path().join("probe.png"),
                max_size: 64,
                region: None,
                page: None,
                background: None,
                apart: false,
            })
            .err()
            .is_some_and(unsupported),
        "_doc.inspect" => b.inspect(&json!({})).err().is_some_and(unsupported),
        other => panic!("no probe for {other}"),
    };
    !missing
}

fn no_leftovers(envs: &[&BackendEnv]) {
    for env in envs {
        assert!(
            wait_until(Duration::from_secs(5), || procs_with_profile(&profile_of(
                env
            ))
            .is_empty()),
            "processes left for {}: {:?}",
            env.session,
            procs_with_profile(&profile_of(env))
        );
    }
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn seed_timing_and_concurrent_sessions() {
    require_hosts();
    let rt = Rt::new();
    let (mut a, env_a) = rt.backend("a");
    let t = Instant::now();
    a.start().unwrap();
    let first = t.elapsed();
    println!("first start (seed + session): {first:.2?}");
    // The first start scans the plug-ins of an installation, which takes up to a minute on macOS and Windows.
    let allowed = Duration::from_secs(if cfg!(target_os = "macos") {
        150
    } else if cfg!(windows) {
        90
    } else {
        20
    });
    assert!(first <= allowed, "first start took {first:?}");
    assert!(env_a.runtime.gimp_profile_seed().is_dir());

    // Later starts take a few seconds on macOS and Windows.
    let later = Duration::from_secs(if cfg!(target_os = "macos") {
        10
    } else if cfg!(windows) {
        8
    } else {
        3
    });
    let (mut b, env_b) = rt.backend("b");
    let t = Instant::now();
    b.start().unwrap();
    let second = t.elapsed();
    println!("second session start: {second:.2?}");
    assert!(second <= later, "later start took {second:?}");

    a.shutdown().unwrap();
    let t = Instant::now();
    a.start().unwrap();
    let restart = t.elapsed();
    println!("restart of a session: {restart:.2?}");
    assert!(restart <= later, "restart took {restart:?}");
    assert_ne!(a.host_info().pid, b.host_info().pid);
    assert!(a.host_info().version.unwrap().starts_with("3.2"));

    let handles: Vec<_> = [(a, env_a.clone(), 120.0), (b, env_b.clone(), 80.0)]
        .into_iter()
        .map(|(mut be, env, w)| {
            std::thread::spawn(move || {
                let info = be.new_document(&new_doc(w, 50.0)).unwrap();
                let again = be.doc_info().unwrap();
                let layers = be.call("_debug.layers", json!({}), &ctx(&env)).unwrap();
                (
                    info.width,
                    again.width,
                    layers["layers"].as_array().unwrap().len(),
                )
            })
        })
        .collect();
    let out: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(out, vec![(120.0, 120.0, 1), (80.0, 80.0, 1)]);
    no_leftovers(&[&env_a, &env_b]);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn documents_snapshots_errors_through_rust() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("s");
    let c = ctx(&env);
    b.start().unwrap();

    assert_eq!(b.doc_info().unwrap_err().code, ErrorCode::InvalidState);
    let info = b.new_document(&new_doc(64.0, 32.0)).unwrap();
    assert_eq!((info.width, info.height, info.items), (64.0, 32.0, 1));
    assert_eq!(info.backend, BackendKind::Gimp);
    assert_eq!(info.path, None);
    assert_eq!(
        b.call("_debug.pixel", json!({"x": 3, "y": 3}), &c).unwrap()["rgba"],
        json!([255, 0, 0, 255])
    );

    b.snapshot_take(SnapshotId(7)).unwrap();
    b.new_document(&new_doc(8.0, 8.0)).unwrap();
    assert_eq!(b.doc_info().unwrap().width, 8.0);
    assert_eq!(b.snapshot_restore(SnapshotId(7)).unwrap().width, 64.0);
    assert_eq!(b.doc_info().unwrap().width, 64.0);
    b.snapshot_drop(SnapshotId(7)).unwrap();
    assert_eq!(
        b.snapshot_restore(SnapshotId(7)).unwrap_err().code,
        ErrorCode::NotFound
    );

    let e = b.call("gimp.no.such", json!({}), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported);
    assert!(e.message.contains("gimp.no.such"));

    // a Python exception in an op is HOST_ERROR with the traceback, and the host stays healthy
    let e = b.call("_debug.pixel", json!({}), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::HostError);
    assert!(e.details["host_message"].is_string(), "{:?}", e.details);
    assert!(e.details["traceback"].is_string());
    assert!(b.is_alive());
    assert_eq!(b.doc_info().unwrap().width, 64.0);

    // the bridge's remedy replaces the code's generic hint (which talks about opening a document)
    let rect = json!({"x": 500, "y": 500, "width": 10, "height": 10});
    b.call("gimp.select.rect", rect, &c).unwrap();
    let fill = json!({"layer": "Background", "color": "#000000"});
    let e = b.call("gimp.draw.fill", fill, &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidState);
    let fix = e.fix_hint.unwrap();
    assert!(fix.contains("gimp.select.set"), "{fix}");
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn kill_9_is_host_crashed_and_recover_restores_the_checkpoint() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("s");
    let c = ctx(&env);
    b.start().unwrap();
    b.new_document(&new_doc(40.0, 30.0)).unwrap();

    let pid = b.host_info().pid.unwrap();
    sumi_core::sys::kill(pid);
    let e = b.call("_debug.layers", json!({}), &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::HostCrashed, "{e:?}");
    assert!(!b.is_alive());
    no_leftovers(&[&env]);
    assert_eq!(b.doc_info().unwrap_err().code, ErrorCode::HostCrashed);

    // a plain recover brings up an empty host
    assert!(b.recover(None).unwrap().is_none());
    assert!(b.is_alive());

    assert!(
        bridge_has(&mut b, &env, "_doc.save"),
        "the bridge lacks {}",
        "_doc.save"
    );
    let work = tempfile::tempdir().unwrap();
    let original = work.path().join("orig.xcf");
    b.new_document(&new_doc(40.0, 30.0)).unwrap();
    b.save_document(&original).unwrap();
    let cp = rt.dir.path().join("sessions/s/checkpoint.xcf");
    let t = Instant::now();
    b.checkpoint_write(&cp).unwrap();
    println!("checkpoint_write 40x30: {:.2?}", t.elapsed());
    assert_eq!(
        b.doc_info().unwrap().path.as_deref(),
        Some(original.as_path())
    );

    let pid = b.host_info().pid.unwrap();
    sumi_core::sys::kill(pid);
    assert_eq!(
        b.call("_debug.layers", json!({}), &c).unwrap_err().code,
        ErrorCode::HostCrashed
    );
    assert!(!b.is_alive());
    let info = b.recover(Some(&cp)).unwrap().expect("restored");
    assert_eq!(info.path.as_deref(), Some(original.as_path()));
    assert_eq!((info.width, info.height), (40.0, 30.0));
    assert_eq!(
        b.doc_info().unwrap().path.as_deref(),
        Some(original.as_path())
    );
    assert_eq!(
        b.call("_debug.pixel", json!({"x": 1, "y": 1}), &c).unwrap()["rgba"],
        json!([255, 0, 0, 255])
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn timeout_kills_gimp_and_its_process_group() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("s");
    b.start().unwrap();
    b.new_document(&new_doc(10.0, 10.0)).unwrap();
    let pid = b.host_info().pid.unwrap();
    let mut c = ctx(&env);
    c.in_script = true;
    c.deadline = Some(Instant::now() + Duration::from_secs(1));
    let t = Instant::now();
    let e = b.call("_debug.sleep", json!({"ms": 5000}), &c).unwrap_err();
    let took = t.elapsed();
    println!("timeout after {took:.2?}");
    assert_eq!(e.code, ErrorCode::HostCrashed);
    assert_eq!(e.details["reason"], "timeout");
    assert!(took >= Duration::from_millis(900) && took < Duration::from_millis(2500));
    assert!(!b.is_alive());
    assert!(!pid_alive(pid));
    no_leftovers(&[&env]);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn shutdown_and_drop_leave_no_processes() {
    require_hosts();
    let rt = Rt::new();
    let (mut a, env_a) = rt.backend("a");
    a.start().unwrap();
    assert!(!procs_with_profile(&profile_of(&env_a)).is_empty());
    let t = Instant::now();
    a.shutdown().unwrap();
    println!("shutdown took {:.2?}", t.elapsed());
    assert!(!a.is_alive());
    no_leftovers(&[&env_a]);

    let (mut b, env_b) = rt.backend("b");
    b.start().unwrap();
    b.new_document(&new_doc(10.0, 10.0)).unwrap();
    assert!(!procs_with_profile(&profile_of(&env_b)).is_empty());
    drop(b);
    no_leftovers(&[&env_b]);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn open_save_export_preview_through_rust() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("s");
    b.start().unwrap();
    for op in [
        "_doc.open",
        "_doc.save",
        "_doc.export",
        "_doc.preview",
        "_doc.inspect",
    ] {
        assert!(bridge_has(&mut b, &env, op), "the bridge lacks {}", op);
    }
    let work = tempfile::tempdir().unwrap();
    let w = work.path();
    b.new_document(&NewDocument {
        width: 1024.0,
        height: 768.0,
        background: Some("#3366cc".into()),
        resolution: None,
        mode: None,
        units: None,
    })
    .unwrap();
    let png = w.join("in.png");
    let exported = b
        .export(&ExportRequest {
            path: png.clone(),
            format: "png".into(),
            overwrite: true,
            options: json!({}),
        })
        .unwrap();
    assert_eq!((exported.width, exported.height), (Some(1024), Some(768)));
    assert!(png.is_file() && exported.bytes > 0);

    let info = b.open_document(&png).unwrap();
    assert_eq!(info.path.as_deref(), Some(png.as_path()));
    assert_eq!(info.format.as_deref(), Some("png"));
    assert_eq!((info.width, info.height), (1024.0, 768.0));

    let xcf = w.join("out.xcf");
    let saved = b.save_document(&xcf).unwrap();
    assert!(saved.bytes > 0 && xcf.is_file());
    let info = b.doc_info().unwrap();
    assert_eq!(info.path.as_deref(), Some(xcf.as_path()));
    assert_eq!(info.format.as_deref(), Some("xcf"));

    let jpg = w.join("out.jpg");
    let ex = b
        .export(&ExportRequest {
            path: jpg.clone(),
            format: "jpg".into(),
            overwrite: false,
            options: json!({"quality": 80}),
        })
        .unwrap();
    assert!(jpg.is_file() && ex.bytes > 0);
    assert_eq!(b.doc_info().unwrap().path.as_deref(), Some(xcf.as_path()));

    for (max, want) in [(512u32, (512u32, 384u32)), (2048, (1024, 768))] {
        let p = w.join(format!("prev{max}.png"));
        let t = Instant::now();
        let img = b
            .preview(&PreviewRequest {
                path: p.clone(),
                max_size: max,
                region: None,
                page: None,
                background: None,
                apart: false,
            })
            .unwrap();
        println!("preview {max}: {:.2?}", t.elapsed());
        assert_eq!((img.width, img.height), want);
        assert!(Path::new(&p).is_file());
    }
    let insp = b.inspect(&json!({})).unwrap();
    assert_eq!(insp["layers"].as_array().unwrap().len(), 1);

    // snapshot restore keeps the document path
    b.snapshot_take(SnapshotId(1)).unwrap();
    assert_eq!(
        b.snapshot_restore(SnapshotId(1)).unwrap().path.as_deref(),
        Some(xcf.as_path())
    );
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn checkpoint_timing_for_a_large_image() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("s");
    b.start().unwrap();
    assert!(
        bridge_has(&mut b, &env, "_doc.save"),
        "the bridge lacks {}",
        "_doc.save"
    );
    b.new_document(&new_doc(4000.0, 3000.0)).unwrap();
    let cp = rt.dir.path().join("sessions/s/checkpoint.xcf");
    let t = Instant::now();
    b.checkpoint_write(&cp).unwrap();
    println!(
        "checkpoint_write 4000x3000 (flat fill): {:.2?}, {} bytes",
        t.elapsed(),
        std::fs::metadata(&cp).unwrap().len()
    );
    let t = Instant::now();
    let info = b.recover(Some(&cp)).unwrap().unwrap();
    println!("recover from that checkpoint: {:.2?}", t.elapsed());
    assert_eq!((info.width, info.height), (4000.0, 3000.0));
}

/// Insert an Exif block holding only an orientation right after the JPEG's start marker.
fn with_orientation(jpeg: &[u8], value: u8) -> Vec<u8> {
    let mut tiff = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0".to_vec();
    tiff.extend([value, 0, 0, 0, 0, 0, 0]);
    let mut out = jpeg[..2].to_vec();
    out.extend([0xff, 0xe1]);
    out.extend((tiff.len() as u16 + 2).to_be_bytes());
    out.extend(tiff);
    out.extend(&jpeg[2..]);
    out
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn an_oriented_photo_stays_upright_through_crash_recovery() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("o");
    let c = ctx(&env);
    b.start().unwrap();
    let work = tempfile::tempdir().unwrap();
    let jpg = work.path().join("photo.jpg");
    b.new_document(&new_doc(40.0, 20.0)).unwrap();
    b.export(&ExportRequest {
        path: jpg.clone(),
        format: "jpg".into(),
        overwrite: true,
        options: json!({}),
    })
    .unwrap();
    std::fs::write(&jpg, with_orientation(&std::fs::read(&jpg).unwrap(), 6)).unwrap();

    let info = b.open_document(&jpg).unwrap();
    if (info.width, info.height) != (20.0, 40.0) {
        let head = std::fs::read(&jpg).unwrap();
        let again = b.open_document(&jpg).unwrap();
        panic!(
            "opened {}x{} with warnings {:?}; the file starts {:02x?}; opened again: {}x{} with {:?}",
            info.width,
            info.height,
            info.warnings,
            &head[..12.min(head.len())],
            again.width,
            again.height,
            again.warnings
        );
    }
    assert_eq!(info.warnings[0]["code"], "rotated");
    let cp = rt.dir.path().join("sessions/o/checkpoint.xcf");
    b.checkpoint_write(&cp).unwrap();
    let pid = b.host_info().pid.unwrap();
    sumi_core::sys::kill(pid);
    b.call("_debug.layers", json!({}), &c).unwrap_err();
    let info = b.recover(Some(&cp)).unwrap().expect("restored");
    assert_eq!((info.width, info.height), (20.0, 40.0));
    assert!(info.warnings.is_empty(), "{:?}", info.warnings);
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts GIMP")]
fn brushes_that_cannot_repeat_are_listed_and_filters_report_their_bounds() {
    require_hosts();
    let rt = Rt::new();
    let (mut b, env) = rt.backend("bf");
    let c = ctx(&env);
    b.start().unwrap();
    b.new_document(&new_doc(256.0, 256.0)).unwrap();
    b.call("gimp.layer.new", json!({"name": "p"}), &c).unwrap();

    let list = b
        .call("gimp.brush.list", json!({"limit": 1000}), &c)
        .unwrap();
    let random = list["random"].as_array().unwrap().clone();
    let brushes = list["brushes"].as_array().unwrap().clone();
    assert!(!random.is_empty() && random.len() < brushes.len());
    let read = json!({"layer": "p", "x": 0, "y": 0, "width": 256, "height": 256});
    let mut paint = |extra: Value| {
        let mut p = json!({"layer": "p", "size": 40, "points": [[20, 150], [80, 60], [150, 220], [235, 90]]});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        b.call("gimp.draw.clear", json!({"layer": "p"}), &c)
            .unwrap();
        b.call("gimp.draw.paint", p, &c).unwrap();
        let data = b.call("gimp.pixels.read", read.clone(), &c).unwrap()["data"].clone();
        let mut px = base64::Engine::decode(
            &base64::engine::general_purpose::STANDARD,
            data.as_str().unwrap(),
        )
        .unwrap();
        // GIMP leaves any colour it likes in what nobody can see.
        for p in px.chunks_mut(4).filter(|p| p[3] == 0) {
            p.fill(0);
        }
        px
    };
    for brush in &brushes {
        let first = paint(json!({"brush": brush}));
        let differs = (0..2).any(|_| paint(json!({"brush": brush})) != first);
        assert!(!differs || random.contains(brush), "{brush} is not listed");
    }

    // spacing and angle apply to their stroke only
    let block = json!("2. Block 01");
    if brushes.contains(&block) {
        assert!(list["spacing"]["2. Block 01"].as_f64().unwrap() > 0.0);
        let plain = paint(json!({"brush": block}));
        for extra in [
            json!({"brush": block, "spacing": 200}),
            json!({"brush": block, "angle": 45}),
        ] {
            assert!(paint(extra.clone()) != plain, "{extra}");
            assert!(paint(json!({"brush": block})) == plain, "after {extra}");
        }
    }

    let apply = |b: &mut GimpBackend, op: &str| {
        b.call(
            "gimp.layer.new",
            json!({"name": op, "width": 100, "height": 80}),
            &c,
        )
        .unwrap();
        b.call("gimp.filter.apply", json!({"layer": op, "op": op}), &c)
    };
    let waves = apply(&mut b, "gegl:waves").unwrap();
    assert_eq!(waves["resized"], true);
    assert!(waves["x"].as_i64().unwrap() < 0 && waves["width"].as_i64().unwrap() > 100);
    let blur = apply(&mut b, "gegl:gaussian-blur").unwrap();
    assert_eq!(
        (&blur["resized"], &blur["width"], &blur["height"]),
        (&json!(false), &json!(100), &json!(80))
    );
    for (op, resizes) in [("gegl:waves", true), ("gegl:gaussian-blur", false)] {
        let d = b
            .call("gimp.filter.describe", json!({"op": op}), &c)
            .unwrap();
        assert_eq!(d["resizes_with_defaults"], resizes, "{op}");
    }
    let e = apply(&mut b, "gegl:variable-blur").unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError, "{e:?}");
}

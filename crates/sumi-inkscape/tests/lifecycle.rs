mod common;
use common::*;
use serde_json::json;
use std::time::Instant;
use sumi_core::*;

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn start_is_fast_and_documents_open_and_save() {
    require_hosts();
    let mut r = Rig::new();
    let t = Instant::now();
    r.b.start().unwrap();
    let ms = t.elapsed().as_millis();
    println!("start: {ms} ms, version {:?}", r.b.host_info().version);
    // Inkscape starts more slowly on macOS and Windows than on Linux.
    let allowed = if cfg!(windows) {
        4000
    } else if cfg!(target_os = "macos") {
        3000
    } else {
        1000
    };
    assert!(ms <= allowed, "start took {ms} ms");
    assert!(r.b.is_alive());
    assert!(r.b.host_info().version.unwrap().starts_with("1.4"));
    assert!(r.b.start().is_ok(), "start is idempotent");

    let px =
        r.b.new_document(&NewDocument {
            width: 800.0,
            height: 600.0,
            background: None,
            resolution: None,
            mode: None,
            units: None,
        })
        .unwrap();
    assert_eq!(
        (px.width, px.height, px.units.as_str()),
        (800.0, 600.0, "px")
    );
    assert_eq!(px.items, 0);
    assert!(px.path.is_none());
    let text = r.text();
    assert!(
        text.contains(r#"viewBox="0 0 800 600""#) && text.contains(r#"width="800""#),
        "{text}"
    );

    let mm =
        r.b.new_document(&NewDocument {
            width: 210.0,
            height: 297.0,
            background: Some("#336699".into()),
            resolution: None,
            mode: None,
            units: Some("mm".into()),
        })
        .unwrap();
    assert_eq!((mm.width, mm.height), (210.0, 297.0));
    assert_eq!(mm.items, 1);
    let text = r.text();
    assert!(text.contains(r#"width="210mm""#) && text.contains(r#"height="297mm""#));
    assert!(text.contains(r#"viewBox="0 0 210 297""#));
    assert_eq!(mm.extra["physical_width"], "210mm");

    assert!(
        r.b.new_document(&NewDocument {
            width: 0.0,
            height: 5.0,
            background: None,
            resolution: None,
            mode: None,
            units: None
        })
        .is_err()
    );
    assert_eq!(
        r.b.new_document(&NewDocument {
            width: 5.0,
            height: 5.0,
            background: None,
            resolution: None,
            mode: None,
            units: Some("furlong".into())
        })
        .unwrap_err()
        .code,
        ErrorCode::ValidationError
    );

    let info = r.open_text("a.svg", SIMPLE);
    assert_eq!((info.width, info.height, info.items), (800.0, 600.0, 4));
    assert_eq!(info.format.as_deref(), Some("svg"));
    assert_eq!(info.path.as_ref().unwrap(), &r.path("a.svg"));

    // save writes exactly the current text
    r.set_text(&SIMPLE.replace("Hello", "Bye"));
    let out = r.path("saved.svg");
    let saved = r.b.save_document(&out).unwrap();
    let on_disk = std::fs::read_to_string(&saved.path).unwrap();
    assert_eq!(on_disk, r.text());
    assert_eq!(saved.bytes as usize, on_disk.len());
    assert_eq!(r.b.doc_info().unwrap().path.unwrap(), out);

    // svgz round trip
    let gz = r.path("z.svgz");
    r.b.save_document(&gz).unwrap();
    assert_eq!(&std::fs::read(&gz).unwrap()[..2], &[0x1f, 0x8b]);
    let again = r.b.open_document(&gz).unwrap();
    assert_eq!(again.format.as_deref(), Some("svgz"));
    assert_eq!(again.items, 4);
    assert_eq!(r.text(), on_disk);

    // not found / not svg
    assert_eq!(
        r.b.open_document(&r.path("nope.svg")).unwrap_err().code,
        ErrorCode::NotFound
    );
    std::fs::write(r.path("bad.svg"), "<html/>").unwrap();
    assert_eq!(
        r.b.open_document(&r.path("bad.svg")).unwrap_err().code,
        ErrorCode::ValidationError
    );
    std::fs::write(r.path("bad2.svg"), "<svg").unwrap();
    assert!(r.b.open_document(&r.path("bad2.svg")).is_err());

    // replace_text validates and bumps the generation only on change
    let g0 = r.b.svg().unwrap().generation();
    let same = r.text();
    assert_eq!(r.b.svg().unwrap().replace_text(same).unwrap(), g0);
    assert!(r.b.svg().unwrap().replace_text("<nope/>".into()).is_err());
    assert!(
        r.b.svg()
            .unwrap()
            .replace_text(SIMPLE.replace("sumi", "x"))
            .unwrap()
            > g0
    );
}

#[test]
fn no_document_is_invalid_state() {
    let mut r = Rig::new();
    assert_eq!(r.b.doc_info().unwrap_err().code, ErrorCode::InvalidState);
    assert!(r.b.svg().is_none());
    assert_eq!(
        r.b.snapshot_take(SnapshotId(1)).unwrap_err().code,
        ErrorCode::InvalidState
    );
    assert_eq!(
        r.b.inspect(&json!({})).unwrap_err().code,
        ErrorCode::InvalidState
    );
}

#[test]
fn snapshots_are_exact_and_keep_the_path() {
    let mut r = Rig::new();
    r.open_text("s.svg", SIMPLE);
    let before = r.text();
    r.b.snapshot_take(SnapshotId(1)).unwrap();
    r.set_text(&SIMPLE.replace("fill=\"#ff0000\"", "fill=\"#00ff00\""));
    r.b.snapshot_take(SnapshotId(2)).unwrap();
    assert_ne!(r.text(), before);
    r.b.snapshot_restore(SnapshotId(1)).unwrap();
    assert_eq!(r.text(), before);
    assert_eq!(r.b.doc_info().unwrap().path.unwrap(), r.path("s.svg"));
    r.b.snapshot_restore(SnapshotId(2)).unwrap();
    assert!(r.text().contains("#00ff00"));
    r.b.snapshot_drop(SnapshotId(1)).unwrap();
    assert_eq!(
        r.b.snapshot_restore(SnapshotId(1)).unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(r.b.snapshot_restore(SnapshotId(2)).is_ok());
}

#[test]
fn checkpoint_and_recover_without_a_host() {
    let mut r = Rig::new();
    r.open_text("c.svg", SIMPLE);
    let cp = r.path("checkpoint.svg");
    r.b.checkpoint_write(&cp).unwrap();
    assert_eq!(std::fs::read_to_string(&cp).unwrap(), r.text());
    let meta: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(format!("{}.meta.json", cp.display())).unwrap(),
    )
    .unwrap();
    assert_eq!(meta["doc_path"], r.path("c.svg").to_string_lossy().as_ref());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn a_parked_session_wakes_with_its_text_and_path() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("c.svg", SIMPLE);
    let cp = r.path("checkpoint.svg");
    r.b.checkpoint_write(&cp).unwrap();
    let mut r2 = Rig::new();
    let info = r2.b.recover(Some(&cp)).unwrap().unwrap();
    assert_eq!(info.path.unwrap(), r.path("c.svg"));
    assert_eq!(r2.text(), r.text());
    assert!(r2.b.is_alive());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn killing_inkscape_recovers_with_identical_text() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("k.svg", SIMPLE);
    let (p1, _) = r.preview("p1.png", 200);
    let pid = r.b.host_info().pid.unwrap();
    let before = r.text();
    sumi_core::sys::kill(pid);
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!r.b.is_alive());
    assert!(p1.exists());
    // the next call either works transparently or reports HOST_CRASHED and recovers
    match r.b.preview(&PreviewRequest {
        path: r.path("p2.png"),
        max_size: 200,
        region: None,
        page: None,
        background: None,
        apart: false,
    }) {
        Ok(_) => {}
        Err(e) => {
            assert_eq!(e.code, ErrorCode::HostCrashed);
            r.b.recover(None).unwrap();
        }
    }
    assert_eq!(r.text(), before);
    let (p3, _) = r.preview("p3.png", 200);
    assert!(p3.exists());
    let pid2 = r.b.host_info().pid.unwrap();
    assert_ne!(pid, pid2);
    // crash in the middle of a call: kill, then the call that notices reports HOST_CRASHED or recovers
    sumi_core::sys::kill(pid2);
    let _ = r.call("inkscape.query", json!({}));
    assert_eq!(r.text(), before);
    r.b.shutdown().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(leftover_inkscape(&[pid, pid2]).is_empty());
    assert!(!r.b.is_alive());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn shutdown_leaves_no_process_and_is_idempotent() {
    require_hosts();
    let mut r = Rig::new();
    r.b.start().unwrap();
    let pid = r.b.host_info().pid.unwrap();
    r.b.shutdown().unwrap();
    r.b.shutdown().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(leftover_inkscape(&[pid]).is_empty());
    // dropping a running backend also kills it
    let mut r = Rig::new();
    r.b.start().unwrap();
    let pid = r.b.host_info().pid.unwrap();
    drop(r);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(leftover_inkscape(&[pid]).is_empty());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn two_sessions_run_concurrently() {
    require_hosts();
    let handles: Vec<_> = (0..3)
        .map(|n| {
            std::thread::spawn(move || {
                let mut r = Rig::new();
                r.open_text("c.svg", SIMPLE);
                for i in 0..10 {
                    r.set_text(&SIMPLE.replace("Hello", &format!("t{n}-{i}")));
                    let (p, img) = r.preview("p.png", 128);
                    assert_eq!(img.width, 128);
                    assert!(p.exists());
                }
                r.call(
                    "inkscape.object.align",
                    json!({"ids": ["a", "b"], "h": "left"}),
                )
                .unwrap();
                r.b.host_info().pid.unwrap()
            })
        })
        .collect();
    let pids: Vec<u32> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(
        pids.iter().collect::<std::collections::HashSet<_>>().len(),
        3
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(leftover_inkscape(&pids).is_empty());
}

#[test]
#[cfg_attr(not(sumi_hosts), ignore = "needs SUMI_HOST_TESTS=1: starts Inkscape")]
fn new_duplicate_ids_are_refused_existing_ones_reported() {
    require_hosts();
    let mut r = Rig::new();
    r.open_text("u.svg", SIMPLE);
    // A commit that makes a second element take an existing id is refused...
    let dup = SIMPLE.replace("</svg>", r##"<linearGradient id="a"/></svg>"##);
    let e = r.b.svg().unwrap().replace_text(dup).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert_eq!(e.details["duplicate_ids"], json!(["a"]));
    assert_eq!(r.text(), SIMPLE, "refused text must not be committed");
    assert!(
        r.b.inspect(&json!({}))
            .unwrap()
            .get("duplicate_ids")
            .is_none()
    );

    // ...but a file that already has duplicates opens, is reported, and stays editable.
    let on_disk = SIMPLE.replace(r#"<circle id="b""#, r#"<circle id="a""#);
    std::fs::write(r.path("d.svg"), &on_disk).unwrap();
    r.b.open_document(&r.path("d.svg")).unwrap();
    assert_eq!(
        r.b.inspect(&json!({})).unwrap()["duplicate_ids"],
        json!(["a"])
    );
    r.b.svg()
        .unwrap()
        .replace_text(on_disk.replace("Hello sumi", "edited"))
        .unwrap();
    // Adding a different duplicate on top is still refused.
    let worse = on_disk.replace(r#"id="t""#, r#"id="bg""#);
    let e = r.b.svg().unwrap().replace_text(worse).unwrap_err();
    assert_eq!(e.details["duplicate_ids"], json!(["bg"]));
}

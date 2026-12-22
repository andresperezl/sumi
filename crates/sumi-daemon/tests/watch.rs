//! `session.watch` and `session.history` (docs/watch.md) against the mock backend.

use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use sumi_core::SumiResult;
use sumi_core::mock::{MockControl, MockFactory};
use sumi_core::runtime::{RuntimeLayout, SessionManifest};
use sumi_daemon::DaemonArgs;
use sumi_daemon::client::{Client, ConnectOptions};
use sumi_daemon::testing::{serve_fake, spawn_in_thread};
use sumi_daemon::watch::{history, watch};
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::{ErrorCode, Request, SumiError};

const S: &str = "t";
const SOON: Duration = Duration::from_secs(5);

struct Bench {
    rt: RuntimeLayout,
    factory: MockFactory,
    daemon: Option<JoinHandle<SumiResult<()>>>,
    dir: tempfile::TempDir,
}

impl Bench {
    fn new() -> Bench {
        let dir = tempfile::tempdir().unwrap();
        Bench {
            rt: RuntimeLayout::new(dir.path()),
            factory: MockFactory::default(),
            daemon: None,
            dir,
        }
    }

    fn start(&mut self, idle: Duration) -> Client {
        let mut a = DaemonArgs::new(self.rt.clone(), S);
        (a.idle_timeout, a.undo_depth) = (idle, 20);
        self.daemon = Some(spawn_in_thread(a, Arc::new(self.factory.clone())));
        self.client()
    }

    fn client(&self) -> Client {
        let mut o = ConnectOptions::new(self.rt.clone(), S);
        o.spawn = false;
        Client::connect(&o).unwrap()
    }

    fn close(&mut self) {
        self.client().call("session.close", json!({})).unwrap();
        self.ended();
    }

    fn ended(&mut self) {
        self.daemon.take().unwrap().join().unwrap().unwrap();
    }

    fn control(&self) -> std::sync::MutexGuard<'_, MockControl> {
        self.factory.control.lock().unwrap()
    }

    fn watch(&self, only: Option<&str>) -> Watch {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (rt, only, gone) = (self.rt.clone(), only.map(str::to_string), stop.clone());
        std::thread::spawn(move || {
            watch(&rt, only.as_deref(), &mut |v| {
                tx.send(v.clone()).is_ok() && !gone.load(Ordering::SeqCst)
            })
        });
        Watch { rx, stop }
    }

    fn past(&self) -> Vec<Value> {
        // The history is written just after the reply; the next request waits for it.
        if self.daemon.is_some() {
            self.client().call("session.ping", json!({})).unwrap();
        }
        let h = history(&self.rt, S, &json!({})).unwrap();
        h["changes"].as_array().unwrap().clone()
    }

    fn drawn(&self) -> usize {
        self.control()
            .calls
            .iter()
            .filter(|c| *c == "preview")
            .count()
    }
}

struct Watch {
    rx: Receiver<Value>,
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Watch {
    /// The next line of this type; others are passed over.
    fn next(&self, kind: &str) -> Value {
        let until = Instant::now() + SOON;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(v) if v["type"] == kind => return v,
                Ok(_) => {}
                Err(_) => panic!("no {kind} line"),
            }
        }
    }

    fn state(&self, state: &str) -> Value {
        loop {
            let v = self.next("session");
            if v["state"] == state {
                return v;
            }
        }
    }

    fn quiet_for(&self, ms: u64) -> Vec<Value> {
        std::thread::sleep(Duration::from_millis(ms));
        self.rx.try_iter().collect()
    }
}

fn layer(c: &mut Client, name: &str) {
    c.call("gimp.layer.new", json!({"name": name})).unwrap();
}

fn new_doc(c: &mut Client) {
    let p = json!({"backend": "gimp", "width": 80, "height": 60});
    c.call("session.new", p).unwrap();
}

fn short(v: &Value) -> (u64, String, u64, Option<u64>) {
    (
        v["seq"].as_u64().unwrap(),
        v["kind"].as_str().unwrap().to_string(),
        v["round"].as_u64().unwrap(),
        v["same_as"].as_u64(),
    )
}

#[test]
fn every_committed_change_is_told_once_and_in_order() {
    let mut b = Bench::new();
    let w = b.watch(None);
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    layer(&mut c, "a");
    c.call("snapshot.save", json!({"name": "s"})).unwrap();
    layer(&mut c, "b");
    // None of these leaves another state.
    assert!(c.call("gimp.layer.new", json!({"name": "b"})).is_err());
    assert!(
        c.call(
            "script.run",
            json!({"code": "gimp.layer.new({name:'x'}); throw 1"})
        )
        .is_err()
    );
    c.call(
        "script.run",
        json!({"code": "gimp.layer.new({name:'x'})", "rollback": true, "post": {"preview": {}}}),
    )
    .unwrap();
    c.call("doc.inspect", json!({})).unwrap();
    c.call("snapshot.undo", json!({})).unwrap();
    layer(&mut c, "c");
    c.call("snapshot.restore", json!({"name": "s"})).unwrap();
    c.call("snapshot.undo", json!({})).unwrap();
    let file = b.dir.path().join("poster.xcf");
    c.call("session.save", json!({"path": file})).unwrap();
    c.call("session.open", json!({"path": file})).unwrap();

    let want = [
        (1, "new", 0, None),
        (2, "round", 1, None),
        (3, "round", 2, None),
        (4, "undo", 1, Some(2)),
        (5, "round", 2, None),
        (6, "restore", 3, Some(2)),
        (7, "undo", 2, Some(5)),
        (8, "open", 0, None),
    ]
    .map(|(s, k, r, a)| (s, k.to_string(), r, a));
    let told: Vec<_> = want.iter().map(|_| w.next("change")).collect();
    assert_eq!(told.iter().map(short).collect::<Vec<_>>(), want);
    assert_eq!(b.past().iter().map(short).collect::<Vec<_>>(), want);
    assert_eq!(
        told.iter()
            .map(|v| v["doc"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 1, 1, 1, 1, 1, 1, 2]
    );
    assert_eq!(
        (&told[0]["width"], &told[0]["height"]),
        (&json!(80), &json!(60))
    );
    assert!(told.iter().all(|v| v["watch"] == 1 && v["session"] == S));
    b.close();
    let end = w.state("closed");
    assert_eq!(
        (&end["name"], &end["seq"]),
        (&json!("poster.xcf"), &json!(8))
    );
    assert!(w.quiet_for(700).iter().all(|v| v["type"] != "change"));
}

#[test]
fn origin_and_client_pass_through() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    let mut r = Request::new(
        "session.new",
        json!({"backend": "gimp", "width": 8, "height": 8}),
    );
    r.client = Some("mcp-81".into());
    r.origin = Some([("com.example/chat".to_string(), "c-17".to_string())].into());
    assert!(c.request(&r, &mut |_| {}).unwrap().ok);
    layer(&mut c, "a");
    let past = b.past();
    assert_eq!(past[0]["origin"], json!({"com.example/chat": "c-17"}));
    assert_eq!(
        (&past[0]["client"], &past[0]["cmd"]),
        (&json!("mcp-81"), &json!("session.new"))
    );
    assert_eq!(
        (&past[1]["client"], &past[1]["origin"]),
        (&Value::Null, &Value::Null)
    );
    let first = b.watch(None).next("session");
    assert_eq!(
        (&first["origin"], &first["frame"]),
        (&past[0]["origin"], &Value::Null)
    );
    b.close();
}

#[test]
fn a_watched_session_gets_a_picture_once_it_is_quiet_and_an_unwatched_one_does_not() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    std::thread::sleep(Duration::from_millis(2600));
    assert_eq!(b.drawn(), 0);

    let w = b.watch(Some(S));
    let f = w.next("frame");
    assert_eq!(f["seq"], 1);
    assert!(Path::new(f["path"].as_str().unwrap()).is_file());
    // Without a pause they share the last one's.
    for n in 0..5 {
        layer(&mut c, &format!("l{n}"));
    }
    assert_eq!(w.next("frame")["seq"], 6);
    assert_eq!(b.drawn(), 2);
    // A state that is back has its picture already.
    layer(&mut c, "z");
    assert_eq!(w.next("frame")["seq"], 7);
    c.call("snapshot.undo", json!({})).unwrap();
    let again = w.next("frame");
    assert_eq!(again["seq"], 8);
    assert!(again["path"].as_str().unwrap().ends_with("000006.png"));
    assert!(w.quiet_for(300).is_empty());
    assert_eq!(b.drawn(), 3);
    let past = b.past();
    assert_eq!(past[1]["frame"], Value::Null);
    assert_eq!(past[7]["frame"]["path"], again["path"]);
    // A viewer that starts now needs no history to show the session.
    let first = b.watch(None).next("session");
    assert_eq!(
        (&first["frame"]["seq"], &first["frame"]["path"]),
        (&json!(8), &again["path"])
    );
    b.close();
}

#[test]
fn what_the_agent_previewed_is_the_picture_of_that_change() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    c.call(
        "session.new",
        json!({"backend": "gimp", "width": 2, "height": 2}),
    )
    .unwrap();
    c.call(
        "script.run",
        json!({"code": "gimp.layer.new({name:'a'})", "post": {"preview": {}}}),
    )
    .unwrap();
    layer(&mut c, "b");
    c.call(
        "render.preview",
        json!({"region": {"x": 0, "y": 0, "width": 1, "height": 1}}),
    )
    .unwrap();
    layer(&mut c, "c");
    // What a probe shows is no state of the document.
    c.call(
        "script.run",
        json!({"code": "gimp.layer.new({name:'d'})", "rollback": true, "post": {"preview": {}}}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(50));
    let has: Vec<bool> = b.past().iter().map(|c| !c["frame"].is_null()).collect();
    assert_eq!(has, [false, true, false, false]);
    b.close();
}

#[test]
fn a_crash_is_told_as_what_was_brought_back() {
    let mut b = Bench::new();
    let w = b.watch(None);
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    c.call("session.save", json!({"path": b.dir.path().join("a.xcf")}))
        .unwrap();
    layer(&mut c, "a");
    // It dies of the checkpoint that comes before the next round.
    b.control().crash_next_checkpoint = true;
    assert!(c.call("gimp.layer.new", json!({"name": "b"})).is_err());
    let last = std::iter::repeat_with(|| w.next("change"))
        .find(|v| v["kind"] == "recovered")
        .unwrap();
    assert_eq!(
        (&last["client"], &last["cmd"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(last["lost_rounds"], 1, "{last}");
    assert_eq!(last["same_as"], 1);
    let seqs: Vec<u64> = b
        .past()
        .iter()
        .map(|c| c["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>());
    b.close();
}

#[test]
fn a_failed_round_that_took_the_host_with_it_does_not_appear() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    b.control().crash_next_call = true;
    assert!(c.call("gimp.layer.new", json!({"name": "a"})).is_err());
    assert_eq!(b.past().len(), 1);
    layer(&mut c, "b");
    assert_eq!(short(&b.past()[1]), (2, "round".into(), 1, None));
    b.close();
}

#[test]
fn watching_neither_wakes_nor_keeps_alive_and_outlasts_the_daemon() {
    let mut b = Bench::new();
    let w = b.watch(None);
    let mut c = b.start(Duration::from_secs(1));
    new_doc(&mut c);
    layer(&mut c, "a");
    drop(c);
    let started = Instant::now();
    b.ended();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(w.state("parked")["seq"], 2);
    w.quiet_for(1200);
    assert!(!b.rt.socket_path(S).exists());

    let mut c = b.start(Duration::ZERO);
    w.state("running");
    c.call("gimp.layer.new", json!({"name": "b"})).unwrap();
    let v = w.next("change");
    // Waking changed nothing.
    assert_eq!(short(&v), (3, "round".into(), 2, None));
    b.close();
    w.state("closed");

    // A new document in the same session goes on counting.
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    let v = w.next("change");
    assert_eq!((v["seq"].as_u64(), v["doc"].as_u64()), (Some(4), Some(2)));
    b.close();
}

#[test]
fn a_session_too_short_to_be_met_is_told_from_disk() {
    let mut b = Bench::new();
    let w = b.watch(None);
    w.quiet_for(100);
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    layer(&mut c, "a");
    b.close();
    assert_eq!(w.next("change")["seq"], 1);
    assert_eq!(w.next("change")["seq"], 2);
    // One that starts now begins with the session as it is, and leaves the past to the history.
    let late = b.watch(None);
    let v = late.next("session");
    assert_eq!((&v["state"], &v["seq"]), (&json!("closed"), &json!(2)));
    assert!(late.quiet_for(700).is_empty());
}

#[test]
fn history_is_paged_from_the_newest() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    for n in 0..9 {
        layer(&mut c, &format!("l{n}"));
    }
    let rt = b.rt.clone();
    b.past();
    let page = |p: Value| {
        let h = history(&rt, S, &p).unwrap();
        let seqs: Vec<u64> = h["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["seq"].as_u64().unwrap())
            .collect();
        assert_eq!(h["seq"], 10);
        (seqs, h["more"] == true)
    };
    assert_eq!(page(json!({"limit": 3})), (vec![8, 9, 10], true));
    assert_eq!(
        page(json!({"limit": 3, "before": 8})),
        (vec![5, 6, 7], true)
    );
    assert_eq!(page(json!({"after": 8})), (vec![9, 10], false));
    assert_eq!(
        page(json!({"after": 2, "before": 5, "limit": 1})),
        (vec![4], true)
    );
    b.close();
    assert!(!page(json!({"limit": 10})).1);
    assert_eq!(
        history(&b.rt, "other", &json!({})).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn a_ninth_observer_is_refused_and_a_stuck_one_delays_nobody() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    let addr = sumi_core::runtime::socket_address(&b.rt.socket_path(S)).unwrap();
    let mut stuck: Vec<_> = (0..8)
        .map(|_| {
            let mut s = std::os::unix::net::UnixStream::connect(&addr).unwrap();
            write_frame(&mut s, &Request::new("session.watch", json!({}))).unwrap();
            // Served, and from here on it reads nothing.
            read_frame(&mut s).unwrap().unwrap();
            s
        })
        .collect();
    let w = b.watch(Some(S));
    let e = w.next("error");
    assert_eq!(e["error"]["code"], "RESOURCE_LIMIT");
    let started = Instant::now();
    for n in 0..1500 {
        layer(&mut c, &format!("l{n}"));
    }
    assert!(started.elapsed() < Duration::from_secs(20));
    // A place that is given up is taken by the one that waits.
    stuck.pop();
    let until = Instant::now() + Duration::from_secs(8);
    while Instant::now() < until && w.rx.try_iter().all(|v| v["type"] != "change") {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(Instant::now() < until);
    b.close();
}

#[test]
fn an_older_daemon_is_left_alone() {
    let b = Bench::new();
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    let h = serve_fake(&b.rt, S, move |r| {
        if r.cmd == "session.close" {
            return Ok(json!({}));
        }
        seen.store(true, Ordering::SeqCst);
        Err(SumiError::unknown_command(&r.cmd))
    });
    let lock = std::fs::File::create(b.rt.lock_path(S)).unwrap();
    lock.lock().unwrap();
    std::fs::write(b.rt.pid_path(S), "77\n").unwrap();
    let m = json!({"name": S, "state": "running", "pid": 77, "protocol": 1, "build": "sumi 0.1.0",
        "backend": "gimp", "doc_path": "/w/a.xcf", "dirty": false, "round": 3, "checkpoint": null,
        "document": true, "created_unix_ms": 0, "last_used_unix_ms": 0});
    std::fs::write(b.rt.manifest_path(S), m.to_string()).unwrap();
    let w = b.watch(None);
    let v = w.next("session");
    assert_eq!(
        (&v["state"], &v["name"]),
        (&json!("unsupported"), &json!("a.xcf"))
    );
    w.quiet_for(700);
    assert!(!asked.load(Ordering::SeqCst));
    b.client().call("session.close", json!({})).unwrap();
    h.join().unwrap();
}

#[test]
fn a_history_goes_after_thirty_days_and_its_numbers_do_not_come_back() {
    let mut b = Bench::new();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    layer(&mut c, "a");
    b.close();
    let path = b.rt.manifest_path(S);
    let mut m = SessionManifest::read(&path).unwrap();
    m.last_used_unix_ms -= 31 * 24 * 60 * 60 * 1000;
    m.write_atomic(&path).unwrap();
    // Any daemon does it.
    let mut a = DaemonArgs::new(b.rt.clone(), "other");
    a.idle_timeout = Duration::ZERO;
    let other = spawn_in_thread(a, Arc::new(b.factory.clone()));
    let until = Instant::now() + SOON;
    while !b.past().is_empty() {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(10));
    }
    sumi_daemon::client::stop_all(&b.rt).unwrap();
    other.join().unwrap().unwrap();
    let mut c = b.start(Duration::ZERO);
    new_doc(&mut c);
    assert_eq!(b.past()[0]["seq"], 3);
    b.close();
}

//! What a watcher costs the agent, and what it sees of real hosts (docs/watch.md).

use serde_json::{Value, json};
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use sumi_core::runtime::RuntimeLayout;
use sumi_daemon::client::{Client, ConnectOptions};
use sumi_e2e::*;
use sumi_protocol::Request;

struct Watcher {
    child: Child,
    rx: Receiver<(Instant, Value)>,
}

impl Watcher {
    fn start(env: &Env, args: &[&str]) -> Watcher {
        let mut c = env.command();
        c.args(args).arg("session.watch").stderr(Stdio::null());
        if args.is_empty() {
            c.arg("--all");
        }
        let mut child = c.spawn().unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send((Instant::now(), serde_json::from_str(&line).unwrap()));
            }
        });
        Watcher { child, rx }
    }

    fn until(&self, what: &str, found: impl Fn(&Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok((_, v)) if found(&v) => return v,
                Ok(_) => {}
                Err(_) => panic!("never saw {what}"),
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn paint(ink: bool, n: usize) -> String {
    let (x, y) = (n * 37 % 700, n * 53 % 500);
    if ink {
        format!("svg.el('rect', {{x:{x}, y:{y}, width:60, height:40, fill:'#c03020'}})")
    } else {
        format!(
            "gimp.text.new({{text:'round {n}', x:{x}, y:{y}, size:40, color:'#c03020', name:'t{n}'}}); gimp.layer.delete({{layer:'t{n}'}}); gimp.layer.new({{name:'l{n}', width:50, height:50, x:{x}, y:{y}, fill:'#204080'}}); gimp.layer.delete({{layer:'l{n}'}})"
        )
    }
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_watcher_sees_changes_pictures_and_the_end() {
    require_e2e!();
    let env = Env::new();
    let w = Watcher::start(&env, &[]);
    for (s, ink) in [("g", false), ("i", true)] {
        let kind = if ink { "inkscape" } else { "gimp" };
        env.ok(
            s,
            "session.new",
            json!({"backend": kind, "width": 1600, "height": 900}),
        );
        env.script_ok(s, &paint(ink, 1), None);
        let f = w.until("a picture", |v| {
            v["type"] == "frame" && v["session"] == s && v["seq"] == 2
        });
        assert_eq!((&f["width"], &f["height"]), (&json!(1024), &json!(576)));
        let bytes = std::fs::read(f["path"].as_str().unwrap()).unwrap();
        assert_eq!(png_size(&bytes), (1024, 576));
        // Larger than a history picture may be: made small in the background.
        env.script_ok(
            s,
            &paint(ink, 2),
            Some(json!({"preview": {"max_size": 1600}})),
        );
        let f = w.until("the agent's own", |v| {
            v["type"] == "frame" && v["session"] == s && v["seq"] == 3
        });
        assert_eq!(f["width"], 1024);
        // The host still has the document.
        env.script_ok(s, &paint(ink, 3), None);
        env.ok(s, "snapshot.undo", json!({}));
        let u = w.until("the undo", |v| v["kind"] == "undo" && v["session"] == s);
        assert_eq!(u["same_as"], 3);
        env.ok(s, "session.close", json!({}));
        w.until("the end", |v| v["state"] == "closed" && v["session"] == s);
        let h = env.ok(s, "session.history", json!({"limit": 1}));
        assert_eq!((&h["seq"], &h["more"]), (&json!(5), &json!(true)));
    }
}

/// A drawing is never enlarged, whatever its units.
#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn a_small_drawing_keeps_its_size() {
    require_e2e!();
    let env = Env::new();
    let w = Watcher::start(&env, &["--session", "i"]);
    let p = json!({"backend": "inkscape", "width": 10, "height": 20, "units": "mm"});
    env.ok("i", "session.new", p);
    let f = w.until("a picture", |v| v["type"] == "frame");
    assert_eq!(f["height"], 76);
}

#[derive(Default)]
struct Run {
    /// From sending the requests to having their answers, in ms.
    total: f64,
    /// The part of it spent before the daemon began.
    queued: f64,
    /// Waits in which a picture was finished: what watching costs.
    hits: Vec<f64>,
    pictures: usize,
    /// What a picture takes, and how long after an answer it was ready.
    one: f64,
    ready: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Pace {
    NoPause,
    /// As often 20 to 40 ms as 1 to 2 s, up to this many ms.
    Random(f64),
    /// Each request comes while a picture is being drawn.
    Aimed,
}

struct Case {
    ink: bool,
    large: bool,
    rounds: usize,
    pace: Pace,
}

fn series(case: &Case, watched: bool) -> Run {
    let env = Env::new();
    let (ink, s) = (case.ink, "s");
    let kind = if ink { "inkscape" } else { "gimp" };
    let (w, h) = if case.large && !ink {
        (12000, 9000)
    } else {
        (1600, 900)
    };
    env.ok(
        s,
        "session.new",
        json!({"backend": kind, "width": w, "height": h}),
    );
    if case.large {
        let fill = if ink {
            "for (let i = 0; i < 20000; i++) svg.el('path', {d:`M${i%1600} ${i%900} q 20 5 40 40 t 30 10`, stroke:'#357', fill:'none', opacity:0.5})"
        } else {
            "for (const n of ['a','b','c']) gimp.layer.new({name:n, fill:'#40608080'})"
        };
        env.script_ok(s, fill, None);
    }
    let watcher = watched.then(|| Watcher::start(&env, &[]));
    let mut o = ConnectOptions::new(RuntimeLayout::new(env.rt_path()), s);
    o.spawn = false;
    let mut c = Client::connect(&o).unwrap();
    let mut run = Run::default();
    if case.pace == Pace::Aimed {
        let t = Instant::now();
        c.call("render.preview", json!({"max_size": 1024})).unwrap();
        run.one = t.elapsed().as_secs_f64() * 1000.0;
        env.script_ok(s, &paint(ink, 999), None);
    }
    let mut frames: Vec<Instant> = vec![];
    // The first is drawn after 2 s, whatever it takes.
    let settle = |frames: &mut Vec<Instant>| {
        std::thread::sleep(Duration::from_secs(3));
        if let Some(w) = &watcher {
            let t = loop {
                let (t, v) =
                    w.rx.recv_timeout(Duration::from_secs(60))
                        .expect("a picture");
                if v["type"] == "frame" {
                    break t;
                }
            };
            frames.push(t);
        }
    };
    settle(&mut frames);
    let mut dice = 7u64;
    let mut asked = vec![];
    let mut ended = Instant::now();
    for n in 0..case.rounds {
        match case.pace {
            Pace::NoPause => {}
            Pace::Random(most) => {
                dice = dice
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let part = (dice >> 33) as f64 / (1u64 << 31) as f64;
                let ms = 10.0 * (most / 10.0).powf(part);
                std::thread::sleep(Duration::from_secs_f64(ms / 1000.0));
            }
            Pace::Aimed if n == 0 => {}
            Pace::Aimed if n % 2 == 1 => {
                // Undisturbed, to learn when one is ready.
                let w = watcher.as_ref().unwrap();
                run.ready = loop {
                    let (t, v) =
                        w.rx.recv_timeout(Duration::from_secs(200))
                            .expect("a picture");
                    if v["type"] == "frame" {
                        frames.push(t);
                        if t > ended {
                            break (t - ended).as_secs_f64() * 1000.0;
                        }
                    }
                };
            }
            Pace::Aimed => {
                let before = run.one * [0.9, 0.7, 0.5, 0.3][n / 2 % 4];
                let ms = (run.ready - before).max(0.0);
                let until = ended + Duration::from_secs_f64(ms / 1000.0);
                std::thread::sleep(until.saturating_duration_since(Instant::now()));
            }
        }
        let r = Request::new("script.run", json!({"code": paint(ink, n)}));
        let t = Instant::now();
        let a = c.request(&r, &mut |_| {}).unwrap();
        ended = Instant::now();
        let took = (ended - t).as_secs_f64() * 1000.0;
        assert!(a.ok, "{a:?}");
        run.total += took;
        run.queued += took - a.ms;
        asked.push((t, ended, took - a.ms));
    }
    std::thread::sleep(Duration::from_millis(100));
    if let Some(w) = &watcher {
        frames.extend(
            w.rx.try_iter()
                .filter(|(_, v)| v["type"] == "frame")
                .map(|(t, _)| t),
        );
    }
    run.pictures = frames.len();
    run.hits = asked
        .iter()
        .filter(|(from, to, queued)| *queued > 1.0 && frames.iter().any(|f| f > from && f < to))
        .map(|(.., queued)| *queued)
        .collect();
    let t = Instant::now();
    c.call("render.preview", json!({"max_size": 1024})).unwrap();
    run.one = run.one.max(t.elapsed().as_secs_f64() * 1000.0);
    run
}

/// The release check, for a machine that does nothing else:
/// `cargo test --release -p sumi-e2e --test watching -- --ignored --nocapture`.
#[test]
#[ignore = "takes about half an hour"]
fn watching_costs_the_agent_at_most_one_percent() {
    require_e2e!();
    let mut bad = vec![];
    for ink in [false, true] {
        for large in [false, true] {
            let host = format!(
                "{} {}",
                if ink { "inkscape" } else { "gimp" },
                if large { "large" } else { "small" }
            );
            if std::env::var("CASES").is_ok_and(|c| !c.contains(&host)) {
                continue;
            }
            let load = || std::fs::read_to_string("/proc/loadavg").unwrap_or_default();
            println!("== {host}, load {}", load().trim());
            let mut say = |ok: bool, line: String| {
                println!("{host}: {line}");
                if !ok {
                    bad.push(format!("{host}: {line}"));
                }
            };
            // No pause: nothing is drawn, and what is left is writing a line per change.
            let case = Case {
                ink,
                large,
                rounds: if large { 60 } else { 200 },
                pace: Pace::NoPause,
            };
            let (mut off, mut on) = (vec![], vec![]);
            for watched in [false, true, true, false, false, true] {
                let r = series(&case, watched);
                assert!(r.hits.is_empty(), "{:?}", r.hits);
                if watched { &mut on } else { &mut off }.push(r);
            }
            let ms = |r: &[Run]| {
                r.iter()
                    .map(|r| format!("{:.0}", r.total))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            say(
                true,
                format!(
                    "no pause: total ms unwatched {} | watched {}, no request met a picture",
                    ms(&off),
                    ms(&on)
                ),
            );
            let round = off.iter().map(|r| r.total).sum::<f64>() / (3 * case.rounds) as f64;

            // Every other request aimed at a picture: how long can one wait?
            let case = Case {
                ink,
                large,
                rounds: if large { 8 } else { 40 },
                pace: Pace::Aimed,
            };
            let r = series(&case, true);
            let worst = r.hits.iter().copied().fold(0.0, f64::max);
            let mean = r.hits.iter().sum::<f64>() / r.hits.len().max(1) as f64;
            say(
                !r.hits.is_empty() && worst <= r.one * 1.3 + 5.0,
                format!(
                    "aimed: {} requests met a picture, waited {mean:.1} ms, at most {worst:.1}; one takes {:.1} and is ready after {:.0}",
                    r.hits.len(),
                    r.one,
                    r.ready
                ),
            );
            let (one, ready) = (r.one, r.ready);

            let most = (ready * 2.0).max(3000.0);
            let case = Case {
                ink,
                large,
                rounds: if large { 40 } else { 300 },
                pace: Pace::Random(most),
            };
            let plain = series(&case, false);
            let r = series(&case, true);
            let cost = r.hits.iter().sum::<f64>() / plain.total * 100.0;
            // Luck decides whether one of a few dozen requests meets a picture; this does not.
            let expected =
                (ready / (ready - one).max(1.0)).ln() / (most / 10.0).ln() * one / 2.0 / round
                    * 100.0;
            say(
                cost <= 1.0 && expected <= 1.0,
                format!(
                    "pauses up to {:.0} s: {} pictures, {} of {} requests met one, waiting grew {cost:.2} % (to be expected {expected:.2} %); total ms {:.0} unwatched, {:.0} watched; queued {:.0}, {:.0}",
                    most / 1000.0,
                    r.pictures,
                    r.hits.len(),
                    case.rounds,
                    plain.total,
                    r.total,
                    plain.queued,
                    r.queued
                ),
            );
        }
    }
    println!(
        "== load {}",
        std::fs::read_to_string("/proc/loadavg")
            .unwrap_or_default()
            .trim()
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

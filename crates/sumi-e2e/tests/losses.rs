//! One principle, tested as one: sumi never goes on silently with a document older than the one
//! its last answer left. Kills the host, the daemon or both at random moments of every stage and
//! compares what is missing with what the next command says is missing.
//!
//! `SUMI_WATCHED=1` adds a watcher, which must see every change once. `SUMI_TRIALS=20` repeats each case that often; the rates are printed. `SUMI_STAGES` picks stages.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sumi_e2e::*;

const S: &str = "loss";

fn trials() -> usize {
    std::env::var("SUMI_TRIALS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1)
}

/// Enough for kills spread over a stage; no test needs good randomness.
fn upto(ms: u64) -> Duration {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos() as u64;
    Duration::from_micros((n / 7 % 1000) * ms)
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Who {
    Host,
    Daemon,
    Both,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Stage {
    Idle,
    AfterReply,
    /// After the answer to a round that made the document much larger; any kind of call is next.
    AfterGrowth,
    Round,
    Export,
    Checkpoint,
    Restoring,
    Parking,
    Waking,
}

struct Case<'a> {
    env: &'a Env,
    ink: bool,
    /// Rounds that were answered.
    acked: BTreeSet<String>,
    next: usize,
    lost: usize,
    told: usize,
}

fn daemon_pid(env: &Env) -> Option<u32> {
    let p = env.rt_path().join("sessions").join(S).join("daemon.pid");
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

fn kill(pid: Option<u32>) {
    if let Some(p) = pid {
        let _ = std::process::Command::new("kill")
            .args(["-9", &p.to_string()])
            .stderr(std::process::Stdio::null())
            .status();
    }
}

fn strike(env: &Env, who: Who) {
    let daemon = daemon_pid(env);
    // Quickly: a stage may last only some milliseconds.
    #[cfg(target_os = "macos")]
    let host = daemon.and_then(|d| sumi_core::sys::descendants(d).first().copied());
    #[cfg(not(target_os = "macos"))]
    let host = daemon.and_then(|d| {
        std::fs::read_dir(format!("/proc/{d}/task"))
            .ok()?
            .flatten()
            .filter_map(|t| std::fs::read_to_string(t.path().join("children")).ok())
            .flat_map(|c| {
                c.split_whitespace()
                    .filter_map(|p| p.parse::<u32>().ok())
                    .collect::<Vec<_>>()
            })
            .next()
    });
    if who != Who::Host {
        kill(daemon);
    }
    if who != Who::Daemon {
        kill(host);
    }
}

impl Case<'_> {
    fn code(&self, name: &str) -> String {
        if self.ink {
            format!("svg.el('rect',{{id:'{name}',x:1,y:1,width:5,height:5}}); return 1")
        } else {
            format!("gimp.layer.new({{name:'{name}', width:8, height:8}}); return 1")
        }
    }

    fn name(&mut self) -> String {
        self.next += 1;
        format!("r{}", self.next)
    }

    fn present(&self) -> Out {
        let (cmd, p) = if self.ink {
            (
                "script.run",
                json!({"code": "return svg.$$('rect,path').map(e => e.id)"}),
            )
        } else {
            ("doc.inspect", json!({}))
        };
        self.env.cmd(S, cmd, p)
    }

    /// `o` answers a round that adds `name`, sent when anything may have happened before.
    fn judge(&mut self, o: &Out, name: &str) {
        if o.ok() || o.err()["details"]["executed"] == true {
            self.acked.insert(name.into());
        }
        let _ = self.settle(o);
    }

    /// What is missing from the document is what sumi said, counting `o` and what it says while
    /// being asked.
    fn settle(&mut self, o: &Out) -> usize {
        let mut said = told(o);
        let mut all = vec![o.stdout.clone()];
        let list = loop {
            let o = self.present();
            all.push(o.stdout.clone());
            if o.ok() {
                break if self.ink {
                    o.json["result"].clone()
                } else {
                    o.json["layers"].clone()
                };
            }
            assert!(all.len() < 6, "{all:?}");
            said += told(&o);
        };
        let there: BTreeSet<String> = list
            .as_array()
            .unwrap_or_else(|| panic!("{all:?}"))
            .iter()
            .filter_map(|l| l.as_str().or_else(|| l["name"].as_str()))
            .map(String::from)
            .collect();
        let gone: BTreeSet<String> = self.acked.difference(&there).cloned().collect();
        assert_eq!(
            said,
            gone.len() as u64,
            "missing {gone:?} but said: {all:?}"
        );
        self.lost += gone.len();
        self.told += usize::from(!gone.is_empty());
        self.acked = self.acked.difference(&gone).cloned().collect();
        gone.len()
    }

    fn grow(&self, name: &str) -> String {
        if self.ink {
            format!(
                "let d='M0 0'; for (let i=0;i<90000;i++) d+=` L${{i%100}} ${{(i*3)%100}}`; svg.el('path',{{d}}); svg.el('rect',{{id:'{name}',x:1,y:1,width:5,height:5}}); return 1"
            )
        } else {
            format!("gimp.layer.new({{name:'{name}', fill:'#406080'}}); return 1")
        }
    }

    fn round(&self, name: &str) -> Out {
        self.env
            .cmd(S, "script.run", json!({"code": self.code(name)}))
    }

    fn add(&mut self) {
        let n = self.name();
        let o = self.round(&n);
        assert!(o.ok(), "{}", o.stdout);
        self.acked.insert(n);
    }

    fn open(&mut self) {
        let backend = if self.ink { "inkscape" } else { "gimp" };
        let size = if self.ink { 100 } else { 2400 };
        self.env.ok(
            S,
            "session.new",
            json!({"backend": backend, "width": size, "height": size}),
        );
        let fill = if self.ink {
            "let d='M0 0'; for (let i=0;i<60000;i++) d+=` L${i%100} ${(i*7)%100}`; svg.el('path',{id:'fill',d}); return 1"
        } else {
            "gimp.layer.new({name:'fill', fill:'#808080'}); gimp.filter.apply({layer:'fill', op:'gegl:noise-rgb'}); return 1"
        };
        self.env.script_ok(S, fill, None);
        // The heavy round may still be in memory only, so it is counted like the others.
        self.acked.insert("fill".into());
        self.add();
        self.add();
    }

    fn checkpoint_stamp(&self) -> Vec<(String, u64, std::time::SystemTime)> {
        let d = self.env.rt_path().join("sessions").join(S);
        let mut v: Vec<_> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let (n, m) = (
                    e.file_name().to_string_lossy().to_string(),
                    e.metadata().ok()?,
                );
                (n.contains("checkpoint") || n.starts_with(".gout"))
                    .then(|| Some((n, m.len(), m.modified().ok()?)))?
            })
            .collect();
        v.sort();
        v
    }

    fn trial(&mut self, stage: Stage, who: Who) {
        let out = self.env.path("out.png");
        self.open();
        match stage {
            Stage::Idle => {
                std::thread::sleep(Duration::from_millis(3200));
                strike(self.env, who);
            }
            Stage::AfterReply => {
                self.add();
                std::thread::sleep(upto(30));
                strike(self.env, who);
            }
            Stage::AfterGrowth => {
                let n = self.name();
                let o = self
                    .env
                    .cmd(S, "script.run", json!({"code": self.grow(&n)}));
                self.judge(&o, &n);
                std::thread::sleep(upto(30));
                strike(self.env, who);
                let next = ["session.info", "render.preview", "doc.inspect"][self.next % 3];
                let first = self.env.cmd(S, next, json!({}));
                let first_said = told(&first)
                    + first.json["notice"]["details"]["lost_rounds"]
                        .as_u64()
                        .unwrap_or(0);
                let gone = self.settle(&first);
                assert!(
                    gone == 0 || first_said > 0,
                    "{next} came first and said nothing of {gone} lost: {}",
                    first.stdout
                );
            }
            Stage::Round | Stage::Export => {
                std::fs::write(&out, "old").unwrap();
                let n = self.name();
                let env = self.env;
                let code = self.code(&n);
                let o = std::thread::scope(|s| {
                    let t = s.spawn(|| match stage {
                        Stage::Round => env.cmd(S, "script.run", json!({"code": code})),
                        _ => env.cmd(S, "doc.export", json!({"path": out, "overwrite": true})),
                    });
                    std::thread::sleep(upto(if stage == Stage::Round { 120 } else { 600 }));
                    strike(env, who);
                    t.join().unwrap()
                });
                if stage == Stage::Export {
                    whole_or_old(&out, o.ok());
                    let _ = self.settle(&o);
                } else {
                    self.judge(&o, &n);
                }
            }
            Stage::Checkpoint => {
                std::thread::sleep(Duration::from_millis(3200));
                self.add();
                let before = self.checkpoint_stamp();
                let t = Instant::now();
                while self.checkpoint_stamp() == before && t.elapsed() < Duration::from_secs(5) {
                    std::thread::sleep(Duration::from_millis(2));
                }
                std::thread::sleep(upto(150));
                strike(self.env, who);
            }
            Stage::Restoring | Stage::Waking => {
                if stage == Stage::Restoring {
                    std::thread::sleep(upto(3500));
                    kill(daemon_pid(self.env));
                } else {
                    term(self.env);
                }
                for _ in 0..2 {
                    let n = self.name();
                    let (env, code) = (self.env, self.code(&n));
                    let o = std::thread::scope(|s| {
                        let t = s.spawn(|| env.cmd(S, "script.run", json!({"code": code})));
                        std::thread::sleep(Duration::from_millis(30) + upto(1500));
                        strike(env, who);
                        t.join().unwrap()
                    });
                    self.judge(&o, &n);
                }
            }
            Stage::Parking => {
                self.add();
                let d = daemon_pid(self.env).unwrap();
                let _ = std::process::Command::new("kill")
                    .args(["-TERM", &d.to_string()])
                    .status();
                std::thread::sleep(upto(400));
                strike(self.env, who);
                wait_until(Duration::from_secs(5), || !pid_alive(d));
            }
        }
        // Whatever happened, the next command is the one that has to say so.
        for _ in 0..2 {
            let n = self.name();
            let o = self.round(&n);
            self.judge(&o, &n);
        }
        let left: Vec<_> = std::fs::read_dir(&self.env.work)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with('.'))
            .collect();
        assert!(left.is_empty(), "left beside the export: {left:?}");
        self.env.cmd(S, "session.close", json!({}));
        self.env.cmd(S, "session.close", json!({}));
        self.acked.clear();
    }
}

/// The loss an answer reports. A daemon that died under the call leaves that to its successor.
fn told(o: &Out) -> u64 {
    if o.ok() {
        return 0;
    }
    let e = o.err();
    // A successor killed before it could take the request ran nothing; the next one tells.
    if e["code"] == "HOST_UNAVAILABLE"
        && e["message"]
            .as_str()
            .is_some_and(|m| m.contains("exited at startup"))
    {
        return 0;
    }
    assert_eq!(e["code"], "HOST_CRASHED", "{}{}", o.stdout, o.stderr);
    let d = &e["details"];
    if d["reason"] == "daemon"
        && d["executed"].is_boolean()
        && d["recovered_round"].is_null()
        && d["checkpoint"].is_null()
    {
        return 0;
    }
    d["lost_rounds"]
        .as_u64()
        .unwrap_or_else(|| panic!("no count: {}", o.stdout))
}

fn term(env: &Env) {
    let d = daemon_pid(env).unwrap();
    let _ = std::process::Command::new("kill")
        .args(["-TERM", &d.to_string()])
        .status();
    assert!(wait_until(Duration::from_secs(15), || !pid_alive(d)));
}

fn whole_or_old(p: &Path, done: bool) {
    let b = std::fs::read(p).expect("the old file is gone");
    let whole = b.ends_with(b"IEND\xaeB`\x82");
    assert!(
        whole || (!done && b == b"old"),
        "a file of {} bytes",
        b.len()
    );
}

/// With `SUMI_WATCHED=1`, somebody watches all the while, and must see every change once.
struct Onlooker(std::process::Child, PathBuf);

impl Onlooker {
    fn start(env: &Env) -> Option<Onlooker> {
        std::env::var_os("SUMI_WATCHED")?;
        let log = env.path("watched.jsonl");
        let out = std::fs::File::create(&log).unwrap();
        let mut c = env.command();
        c.args(["session.watch", "--all"]).stdout(out);
        Some(Onlooker(c.spawn().unwrap(), log))
    }

    fn check(mut self, env: &Env) {
        std::thread::sleep(Duration::from_secs(4));
        self.0.kill().unwrap();
        self.0.wait().unwrap();
        let text = std::fs::read_to_string(&self.1).unwrap();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let of = |kind: &str| lines.iter().filter(|v| v["type"] == kind).count();
        let seen: Vec<u64> = lines
            .iter()
            .filter(|v| v["type"] == "change")
            .map(|v| v["seq"].as_u64().unwrap())
            .collect();
        let past = env.ok(S, "session.history", json!({"limit": 10000}));
        let past: Vec<u64> = past["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["seq"].as_u64().unwrap())
            .collect();
        println!("watched: {} changes, {} pictures", seen.len(), of("frame"));
        assert_eq!(seen, past);
        assert_eq!(past, (1..=past.len() as u64).collect::<Vec<_>>());
    }
}

fn run(ink: bool, stages: &[Stage]) {
    let env = Env::new();
    let onlooker = Onlooker::start(&env);
    // `SUMI_STAGES=AfterGrowth,Round` runs only those.
    let only = std::env::var("SUMI_STAGES").unwrap_or_default();
    for &stage in stages {
        if !only.is_empty() && !only.split(',').any(|o| o == format!("{stage:?}")) {
            continue;
        }
        for who in [Who::Host, Who::Daemon, Who::Both] {
            let mut c = Case {
                env: &env,
                ink,
                acked: BTreeSet::new(),
                next: 0,
                lost: 0,
                told: 0,
            };
            for _ in 0..trials() {
                c.trial(stage, who);
            }
            println!(
                "{} {stage:?} {who:?}: {} trials, {} with losses ({} rounds), all told",
                if ink { "inkscape" } else { "gimp" },
                trials(),
                c.told,
                c.lost
            );
        }
    }
    if let Some(o) = onlooker {
        o.check(&env);
    }
}

const STAGES: [Stage; 9] = [
    Stage::Idle,
    Stage::AfterReply,
    Stage::AfterGrowth,
    Stage::Round,
    Stage::Export,
    Stage::Checkpoint,
    Stage::Restoring,
    Stage::Parking,
    Stage::Waking,
];

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn gimp_never_goes_back_silently() {
    require_e2e!();
    run(false, &STAGES);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn inkscape_never_goes_back_silently() {
    require_e2e!();
    run(true, &STAGES);
}

/// Two clients make rounds at once; whichever of them made rounds that were lost is told.
fn two_clients(ink: bool) {
    let env = &Env::new();
    for who in [Who::Host, Who::Daemon, Who::Both] {
        let mut c = Case {
            env,
            ink,
            acked: BTreeSet::new(),
            next: 0,
            lost: 0,
            told: 0,
        };
        let mut losses = 0;
        for t in 0..trials() {
            c.open();
            let stop = std::sync::atomic::AtomicBool::new(false);
            let c = &c;
            let runs: Vec<(Vec<String>, Vec<Out>)> = std::thread::scope(|s| {
                let ts: Vec<_> = ["A", "B"]
                    .iter()
                    .map(|&me| {
                        let stop = &stop;
                        s.spawn(move || {
                            let (mut acked, mut said) = (Vec::new(), Vec::new());
                            for k in 0.. {
                                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                                    break;
                                }
                                let n = format!("{me}{t}x{k}");
                                let o =
                                    env.cmd_as(me, S, "script.run", json!({"code": c.code(&n)}));
                                if o.ok() || o.err()["details"]["executed"] == true {
                                    acked.push(n);
                                }
                                said.push(o);
                            }
                            (acked, said)
                        })
                    })
                    .collect();
                std::thread::sleep(Duration::from_millis(800) + upto(1700));
                strike(env, who);
                std::thread::sleep(Duration::from_millis(1500));
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                ts.into_iter().map(|t| t.join().unwrap()).collect()
            });
            let mut runs = runs;
            for (me, (_, said)) in ["A", "B"].iter().zip(runs.iter_mut()) {
                said.push(env.cmd_as(me, S, "doc.inspect", json!({})));
            }
            let there = loop {
                let o = c.present();
                if o.ok() {
                    let l = if ink {
                        &o.json["result"]
                    } else {
                        &o.json["layers"]
                    };
                    break l
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|l| l.as_str().or_else(|| l["name"].as_str()))
                        .map(String::from)
                        .collect::<BTreeSet<_>>();
                }
            };
            for (me, (acked, said)) in ["A", "B"].iter().zip(&runs) {
                let gone: Vec<_> = acked.iter().filter(|n| !there.contains(*n)).collect();
                let heard = said
                    .iter()
                    .any(|o| !o.ok() && o.err()["code"] == "HOST_CRASHED" && told(o) > 0);
                assert!(
                    gone.is_empty() || heard,
                    "{who:?}: {me} lost {gone:?} and was not told"
                );
                losses += usize::from(!gone.is_empty());
            }
            env.cmd(S, "session.close", json!({}));
        }
        println!(
            "{} two clients {who:?}: {} trials, {losses} clients with losses, all told",
            if ink { "inkscape" } else { "gimp" },
            trials()
        );
    }
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn two_clients_are_each_told_of_what_they_lost() {
    require_e2e!();
    two_clients(false);
    two_clients(true);
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn many_quick_rounds_in_inkscape_are_all_kept() {
    require_e2e!();
    let env = Env::new();
    let mut c = Case {
        env: &env,
        ink: true,
        acked: BTreeSet::new(),
        next: 0,
        lost: 0,
        told: 0,
    };
    env.ok(
        S,
        "session.new",
        json!({"backend": "inkscape", "width": 100, "height": 100}),
    );
    for _ in 0..trials() {
        for _ in 0..30 {
            c.add();
        }
        kill(daemon_pid(&env));
        let n = c.name();
        let o = c.round(&n);
        assert!(o.ok(), "all of it is on disk: {}", o.stdout);
        c.judge(&o, &n);
    }
    let _: Value = env.ok(S, "session.close", json!({}));
}

//! Watches a session's memory and stops its work before the machine runs out (DESIGN.md §10.2).
//!
//! One thread per daemon. When less than the reserve is available, the sessions agree on which of
//! them to stop through a small registry: the one whose running command took the most, or else the
//! largest. That daemon kills what it started; its executor sees a dead host, finds the reason in
//! [`GuardState`] and recovers the document.

use crate::memory::{self, MemoryKill, MemoryPolicy, Room};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Faster than memory can be filled on current machines: how long the guard may look away.
const FILL_RATE: u64 = 12 << 30;
const LOOK_MIN: Duration = Duration::from_millis(15);
const LOOK_MAX: Duration = Duration::from_millis(400);

/// What the guard saw last.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    /// Memory of the daemon and everything it started.
    pub used: u64,
    /// How much of it came with the command that is running.
    pub grown: u64,
    /// A command was running.
    pub busy: bool,
    pub room: Room,
    pub session_limit: Option<u64>,
    /// Other sessions and their memory, largest first (filled in when something is stopped).
    pub others: Vec<(String, u64)>,
    /// How many sessions of other runtime directories there are, and what they use. Their names are
    /// not this caller's business.
    pub elsewhere: (usize, u64),
}

#[derive(Debug, Default)]
pub struct GuardState {
    last: Mutex<Sample>,
    stop: Mutex<Option<MemoryKill>>,
    /// Tells a running script to end: the session's memory is the script's own.
    script_stop: AtomicBool,
    entry: Mutex<Option<Entry>>,
    cache: AtomicU64,
    cache_cap: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl GuardState {
    pub fn last(&self) -> Sample {
        lock(&self.last).clone()
    }

    /// Why the guard stopped something since the last call.
    pub fn take_stop(&self) -> Option<MemoryKill> {
        lock(&self.stop).take()
    }

    pub fn script_stopped(&self) -> bool {
        self.script_stop.load(Ordering::Relaxed)
    }

    /// A command begins: growth counts from here. Forgets a stop nobody asked about.
    pub fn begin_work(&self) {
        self.script_stop.store(false, Ordering::Relaxed);
        if let Some(e) = lock(&self.entry).as_mut() {
            e.publish(Some(tree_use(std::process::id())));
        }
    }

    pub fn end_work(&self) {
        if let Some(e) = lock(&self.entry).as_mut() {
            e.publish(None);
        }
    }

    /// Open sessions of this user, this one included.
    pub fn sessions(&self) -> u64 {
        peers(&registry_dir()).len() as u64
    }

    pub(crate) fn set_cache(&self, bytes: u64) {
        self.cache.store(bytes, Ordering::Relaxed);
    }

    /// Pixel memory the current (or last) GIMP was started with; 0 = not started here.
    pub fn cache(&self) -> u64 {
        self.cache.load(Ordering::Relaxed)
    }

    pub(crate) fn cache_cap(&self) -> u64 {
        match self.cache_cap.load(Ordering::Relaxed) {
            0 => u64::MAX,
            c => c,
        }
    }

    /// The host ran out of memory: the next one gets half the cache.
    pub fn shrink_cache(&self) {
        self.cache_cap.store(self.cache() / 2, Ordering::Relaxed);
    }
}

// ---- registry: one locked file per running daemon

#[derive(Debug)]
struct Entry {
    path: PathBuf,
    file: File,
    cap: String,
    name: String,
    /// The runtime directory it belongs to.
    home: PathBuf,
    /// Memory at the start of the running command.
    base: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
struct Peer {
    path: PathBuf,
    name: String,
    home: PathBuf,
    cap: String,
    used: u64,
    grown: Option<u64>,
}

fn registry_dir() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .unwrap_or_else(|| {
            // SAFETY: plain syscall.
            PathBuf::from(format!("/tmp/sumi-{}", unsafe { libc::getuid() }))
        });
    base.join("sumi-sessions")
}

pub(crate) fn flock(f: &File, op: i32) -> bool {
    // SAFETY: plain syscall on an open descriptor.
    unsafe { libc::flock(f.as_raw_fd(), op) == 0 }
}

impl Entry {
    fn create(dir: &Path, name: &str, home: &Path, cap: &str) -> std::io::Result<Entry> {
        static N: AtomicU64 = AtomicU64::new(0);
        if !dir.parent().is_some_and(Path::is_dir) {
            memory::private_dir(dir.parent().unwrap_or(dir));
        }
        if !memory::private_dir(dir) {
            return Err(std::io::Error::other("the session registry is not ours"));
        }
        let id = format!(
            "{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        );
        // Others delete unlocked entries: it gets its real name once it is locked.
        let (tmp, path) = (dir.join(format!(".{id}")), dir.join(&id));
        let file = File::create(&tmp)?;
        flock(&file, libc::LOCK_EX);
        let mut e = Entry {
            path: path.clone(),
            file,
            cap: cap.to_string(),
            name: name.to_string(),
            home: home.to_path_buf(),
            base: None,
        };
        e.publish(None);
        std::fs::rename(&tmp, &path)?;
        Ok(e)
    }

    fn publish(&mut self, base: Option<u64>) {
        self.base = base;
        let text = format!(
            "{}\n{}\n{}\n{}\n",
            base.map_or("-".to_string(), |b| b.to_string()),
            self.cap,
            self.name,
            self.home.display()
        );
        let _ = self.file.write_all_at(text.as_bytes(), 0);
        let _ = self.file.set_len(text.len() as u64);
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn peers(dir: &Path) -> Vec<Peer> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        let file_name = e.file_name().to_string_lossy().to_string();
        let Some(pid) = file_name
            .split('-')
            .next()
            .and_then(|p| p.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(f) = File::open(e.path()) else {
            continue;
        };
        if flock(&f, libc::LOCK_SH | libc::LOCK_NB) {
            // Its daemon is gone.
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        let text = std::io::read_to_string(&f).unwrap_or_default();
        let mut l = text.lines();
        let base: Option<u64> = l.next().and_then(|b| b.parse().ok());
        let used = tree_use(pid);
        out.push(Peer {
            path: e.path(),
            cap: l.next().unwrap_or("").to_string(),
            name: l.next().unwrap_or("").to_string(),
            home: l.next().unwrap_or("").into(),
            used,
            grown: base.map(|b| used.saturating_sub(b)),
        });
    }
    out
}

/// Whom to stop when `room` runs low, or None when no session holds enough for it to help.
fn victim<'a>(peers: &'a [Peer], room: &Room, cap: &str) -> Option<&'a Peer> {
    let enough = room.reserve / 2;
    let here = || peers.iter().filter(|p| !room.capped || p.cap == cap);
    here()
        .filter(|p| p.grown.is_some_and(|g| g >= enough))
        .max_by_key(|p| (p.grown, &p.path))
        .or_else(|| {
            here()
                .filter(|p| p.used >= enough)
                .max_by_key(|p| (p.used, &p.path))
        })
}

// ---- processes

/// Everything `root` started, directly or not.
pub(crate) fn descendants(root: u32) -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    let mut next = vec![root];
    while let Some(pid) = next.pop() {
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
            continue;
        };
        for t in tasks.flatten() {
            let kids = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
            for kid in kids.split_whitespace().filter_map(|k| k.parse().ok()) {
                out.push(kid);
                next.push(kid);
            }
        }
    }
    out
}

/// Sum of some `Vm*`/`Rss*` fields of /proc/PID/status, in bytes.
fn status_bytes(pid: u32, keys: &[&str]) -> u64 {
    let t = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    t.lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| keys.contains(k))
        .filter_map(|(_, v)| v.split_whitespace().next()?.parse::<u64>().ok())
        .sum::<u64>()
        * 1024
}

/// Memory that only ending the process would free.
pub fn process_use(pid: u32) -> u64 {
    status_bytes(pid, &["RssAnon", "RssShmem"])
}

/// [`process_use`] of a process and everything it started.
pub fn tree_use(root: u32) -> u64 {
    process_use(root) + descendants(root).into_iter().map(process_use).sum::<u64>()
}

/// Should the kernel ever have to choose, it takes sumi's hosts and not the user's programs.
fn volunteer(pid: u32) {
    let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), "900");
}

pub(crate) fn kill_all(pids: &[u32]) {
    for &p in pids {
        // SAFETY: plain syscall.
        unsafe { libc::kill(p as libc::pid_t, libc::SIGKILL) };
    }
}

// ---- the guard

/// Stops watching when dropped.
pub struct Guard {
    policy: MemoryPolicy,
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Guard {
    pub fn start(policy: &MemoryPolicy, session: &str, runtime: &Path) -> Guard {
        let quit = Arc::new(AtomicBool::new(false));
        let mut thread = None;
        if policy.guarded() {
            let dir = registry_dir();
            let entry = Entry::create(&dir, session, runtime, policy.cap_id()).ok();
            *lock(&policy.state.entry) = entry;
            let (p, q) = (policy.clone(), quit.clone());
            let named = std::thread::Builder::new().name("memory-guard".into());
            thread = named.spawn(move || watch(&p, &dir, &q)).ok();
        }
        Guard {
            policy: policy.clone(),
            quit,
            thread,
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        lock(&self.policy.state.entry).take();
    }
}

fn watch(policy: &MemoryPolicy, dir: &Path, quit: &AtomicBool) {
    let me = std::process::id();
    let scoped = policy.backstop() == "cgroup";
    let mut idle_until = Instant::now();
    let mut known: Vec<u32> = Vec::new();
    while !quit.load(Ordering::Relaxed) {
        let kids = descendants(me);
        let used = process_use(me) + kids.iter().copied().map(process_use).sum::<u64>();
        let rooms = policy.rooms();
        let tight = rooms.iter().copied().min_by_key(Room::headroom);
        let base = lock(&policy.state.entry).as_ref().and_then(|e| e.base);
        let sample = Sample {
            used,
            grown: base.map_or(0, |b| used.saturating_sub(b)),
            busy: base.is_some(),
            room: tight.unwrap_or_default(),
            session_limit: policy.session_limit,
            others: Vec::new(),
            elsewhere: (0, 0),
        };
        *lock(&policy.state.last) = sample.clone();

        if policy.session_limit.is_some_and(|l| used > l) {
            stop(policy, dir, &sample, &kids, "session_limit");
            continue;
        }
        let low = rooms.iter().find(|r| r.headroom() == 0);
        if low.is_some() && Instant::now() >= idle_until {
            // One decision at a time, each on fresh figures: a stop by another session may have
            // been enough.
            let turn = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(dir.join("turn"));
            if let Ok(t) = &turn {
                flock(t, libc::LOCK_EX);
            }
            let all = peers(dir);
            let low = policy.rooms().into_iter().find(|r| r.headroom() == 0);
            let mine = lock(&policy.state.entry).as_ref().map(|e| e.path.clone());
            let target = low
                .as_ref()
                .and_then(|r| victim(&all, r, policy.cap_id()).map(|v| (*r, v.path.clone())));
            match target {
                Some((room, path)) if Some(&path) == mine.as_ref() => {
                    let s = Sample { room, ..sample };
                    stop(policy, dir, &s, &kids, "pressure");
                    continue;
                }
                // Somebody else's turn, or the memory is not ours to give back.
                Some(_) => {}
                None => idle_until = Instant::now() + LOOK_MAX,
            }
        }

        let headroom = rooms.iter().map(Room::headroom).min().unwrap_or(u64::MAX);
        kids.iter()
            .filter(|p| !known.contains(p))
            .for_each(|&p| volunteer(p));
        known = kids;
        if scoped {
            // Half the reserve is for what happens between two looks.
            let more = rooms
                .iter()
                .map(|r| r.available.saturating_sub(r.reserve / 2).max(r.reserve / 2))
                .min()
                .unwrap_or(u64::MAX);
            memory::set_slice_limit(more);
        }
        let nap = Duration::from_secs_f64(headroom as f64 / FILL_RATE as f64);
        std::thread::park_timeout(nap.clamp(LOOK_MIN, LOOK_MAX));
    }
}

/// Sessions of the same runtime by name, largest first, and those of others: only a count and sum.
type Others = (Vec<(String, u64)>, (usize, u64));

/// From (of the same runtime, name, bytes).
fn split(all: impl Iterator<Item = (bool, String, u64)>) -> Others {
    let (ours, rest): (Vec<_>, Vec<_>) = all.partition(|(ours, ..)| *ours);
    let mut named: Vec<(String, u64)> = ours.into_iter().map(|(_, n, b)| (n, b)).collect();
    named.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
    named.truncate(12);
    (named, (rest.len(), rest.iter().map(|(.., b)| b).sum()))
}

/// The sessions that share the limit.
fn account(all: Vec<Peer>, mine: &Path, home: &Path, cap: Option<&str>) -> Others {
    split(
        all.into_iter()
            .filter(|p| p.path != mine && cap.is_none_or(|c| p.cap == c))
            .map(|p| (p.home == home, p.name, p.used)),
    )
}

fn stop(policy: &MemoryPolicy, dir: &Path, sample: &Sample, kids: &[u32], cause: &str) {
    let mine = lock(&policy.state.entry)
        .as_ref()
        .map(|e| (e.path.clone(), e.home.clone()));
    let (others, elsewhere) = mine.map_or_else(Default::default, |(path, home)| {
        let cap = sample.room.capped.then(|| policy.cap_id());
        account(peers(dir), &path, &home, cap)
    });
    let s = Sample {
        others,
        elsewhere,
        ..sample.clone()
    };
    // Set before the kill: the executor asks as soon as the host is gone.
    *lock(&policy.state.stop) = Some(memory::describe(&s, cause));
    *lock(&policy.state.last) = s;
    if process_use(std::process::id()) > sample.used / 2
        && !policy.state.script_stop.swap(true, Ordering::Relaxed)
    {
        // The script holds it: let it end by itself before taking the host down as well.
        std::thread::sleep(Duration::from_millis(500));
        return;
    }
    let before = policy.tightest().available;
    let held: u64 = kids.iter().copied().map(process_use).sum();
    kill_all(kids);
    // The kernel returns a dead process's pages after it is gone from /proc. Until they are back
    // nobody may decide again, or an innocent session goes too.
    let until = Instant::now() + Duration::from_secs(3);
    while policy.tightest().available < before + held / 2 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(name: &str, cap: &str, used: u64, grown: Option<u64>) -> Peer {
        Peer {
            path: name.into(),
            name: name.into(),
            home: "/rt".into(),
            cap: cap.into(),
            used,
            grown,
        }
    }

    #[test]
    fn the_command_that_grows_is_stopped_before_the_largest_session() {
        let mut room = Room {
            limit: 1000,
            available: 10,
            reserve: 100,
            capped: false,
        };
        let pick = |ps: &[Peer], r: &Room| victim(ps, r, "/a").map(|p| p.name.clone());
        let big = peer("big", "/b", 600, None);
        let runaway = peer("runaway", "/a", 200, Some(150));
        let small = peer("small", "/a", 30, Some(5));
        let all = [big.clone(), runaway, small.clone()];
        assert_eq!(pick(&all, &room).as_deref(), Some("runaway"));
        assert_eq!(
            pick(&[big.clone(), small.clone()], &room).as_deref(),
            Some("big")
        );
        // Stopping small ones would not help.
        assert_eq!(pick(&[small], &room), None);
        // A limit concerns only the sessions under it.
        room.capped = true;
        assert_eq!(pick(&[big], &room), None);
    }

    #[test]
    fn sessions_of_other_runtimes_are_counted_but_not_named() {
        let mut secret = peer("secret", "", 70, None);
        secret.home = "/elsewhere".into();
        let all = vec![peer("me", "", 5, None), peer("ours", "", 40, None), secret];
        let got = |cap| account(all.clone(), Path::new("me"), Path::new("/rt"), cap);
        assert_eq!(got(None), (vec![("ours".to_string(), 40)], (1, 70)));
        // Closing what is outside our limit would not help.
        assert_eq!(got(Some("/cap")), (vec![], (0, 0)));
    }

    #[test]
    fn entries_vanish_with_their_daemon() {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path().join("reg");
        let mut e = Entry::create(&dir, "one", Path::new("/rt"), "/cap").unwrap();
        e.publish(Some(0));
        let p = peers(&dir);
        assert_eq!(
            (p.len(), p[0].name.as_str(), p[0].cap.as_str()),
            (1, "one", "/cap")
        );
        assert_eq!(p[0].home, Path::new("/rt"));
        assert!(p[0].used > 0 && p[0].grown.unwrap() > 0);
        std::fs::write(dir.join("999999-0"), "-\n\nstale\n").unwrap();
        assert_eq!(peers(&dir).len(), 1);
        assert!(!dir.join("999999-0").exists());
        drop(e);
        assert!(peers(&dir).is_empty());
    }

    #[test]
    fn children_are_found_and_counted() {
        let mut c = std::process::Command::new("sleep")
            .arg("5")
            .spawn()
            .unwrap();
        assert!(descendants(std::process::id()).contains(&c.id()));
        assert!(tree_use(std::process::id()) > process_use(c.id()));
        c.kill().unwrap();
        c.wait().unwrap();
    }
}

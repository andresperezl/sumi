//! Session state owned by the executor thread: the backend, rounds, the undo ring, named
//! snapshots, checkpoints, crash recovery, parking and the manifest (DESIGN.md §7, §9).

use crate::DaemonArgs;
use crate::conn::Written;
use crate::history::{Feed, History, LONGEST_SIDE};
use crate::util::{Log, now_ms};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use sumi_core::disk;
use sumi_core::files::Journal;
use sumi_core::guard::{self, Guard};
use sumi_core::memory;
use sumi_core::runtime::{
    Checkpoint, KeptSnapshot, NextCheckpoint, RuntimeLayout, SavedFile, SessionManifest,
    SessionState,
};
use sumi_core::*;
use sumi_protocol::Request;
use sumi_protocol::messages::build_id;
use sumi_script::ScriptEngine;

/// A commit is checkpointed once the daemon has been quiet for this long.
pub(crate) const CHECKPOINT_IDLE: Duration = Duration::from_secs(2);
/// A session that is never quiet is checkpointed this long after its last checkpoint, or later
/// when writing one is slow (see [`Session::checkpoint_if_busy`]).
pub(crate) const CHECKPOINT_BUSY: Duration = Duration::from_secs(2);
/// Writing a checkpoint that takes no longer than this is always worth it before a round starts.
const CHECKPOINT_CHEAP: Duration = Duration::from_millis(250);
/// A daemon without a document (after a catalogue lookup, or a failed session.new) is only worth
/// keeping for the next lookup.
const IDLE_WITHOUT_DOC: Duration = Duration::from_secs(60);
/// Upper bound on how long the executor sleeps (SIGTERM is polled at this rate).
/// When to try again after a checkpoint could not be written.
const CHECKPOINT_RETRY: Duration = Duration::from_secs(15);
/// An idle session keeps its swap file on a disk that is short for this long.
const POLL_CAP: Duration = Duration::from_millis(200);

#[derive(Debug, Clone)]
pub(crate) struct NamedSnap {
    pub id: SnapshotId,
    pub round: u64,
    pub created_unix_ms: u64,
    /// Size of the document it was taken of: the most it can hold on its own.
    pub full: u64,
    /// What only this snapshot still holds, as far as the undo steps do not account for it.
    pub held: u64,
    /// Where it was kept while the session was parked.
    pub file: Option<PathBuf>,
    /// See [`KeptSnapshot::state`].
    pub state: Option<u64>,
}

impl NamedSnap {
    fn hold(&mut self, bytes: u64) {
        self.held = self.full.min(self.held + bytes);
    }
}

/// One undo step: the state before a round and the pixels (or text) only it still holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct UndoStep {
    pub id: SnapshotId,
    pub bytes: u64,
    /// See [`History::state`].
    pub state: Option<u64>,
}

/// How to get an equivalent of the document back when there is no checkpoint yet.
#[derive(Debug, Clone)]
pub(crate) enum Origin {
    New(NewDocument, u64),
    File(SavedFile),
}

impl Origin {
    /// The state it brings back, if it still does.
    fn rev(&self) -> Option<u64> {
        match self {
            Origin::New(_, rev) => Some(*rev),
            Origin::File(f) => f.unchanged().then_some(f.rev),
        }
    }
}

/// A source the document can be brought back from.
#[derive(Debug, Clone)]
enum Source {
    Checkpoint(Checkpoint),
    Origin(Origin),
}

impl Source {
    /// (round, state, dirty)
    fn at(&self) -> (u64, u64, bool) {
        match self {
            Source::Checkpoint(c) => (c.round, c.rev, c.dirty),
            Source::Origin(Origin::File(f)) => (f.round, f.rev, false),
            Source::Origin(Origin::New(_, rev)) => (0, *rev, false),
        }
    }
}

/// Pre-round snapshot taken before a mutating request.
pub(crate) struct Pre {
    pub id: SnapshotId,
    pub gen0: Option<u64>,
    started: Instant,
    /// A save inside a run that is undone did not happen.
    dirty: bool,
    origin: Option<Origin>,
    path: Option<PathBuf>,
}

type ManifestKey = (
    Option<BackendKind>,
    Option<PathBuf>,
    bool,
    u64,
    Option<u64>,
    bool,
    u64,
    bool,
    Option<String>,
);

pub(crate) struct Session {
    pub args: DaemonArgs,
    pub rt: RuntimeLayout,
    pub name: String,
    pub session_dir: PathBuf,
    pub factory: Arc<dyn BackendFactory>,
    pub env: BackendEnv,
    pub log: Log,
    pub stopping: Arc<AtomicBool>,

    pub backend: Option<Box<dyn Backend>>,
    pub engine: Option<ScriptEngine>,
    pub kind: Option<BackendKind>,
    pub has_doc: bool,
    pub doc_path: Option<PathBuf>,
    pub round: u64,
    /// Which state of the document this is; see [`SessionManifest::rev`].
    pub rev: u64,
    /// What went missing without the caller having been told: it blocks the next command.
    pub notice: Option<SumiError>,
    /// See [`SessionManifest::round_clients`] and [`SessionManifest::owed`].
    pub round_clients: BTreeMap<u64, String>,
    pub owed: Option<(SumiError, BTreeSet<String>)>,
    /// The client of the running request.
    pub caller: Option<String>,
    pub files: Arc<Journal>,
    /// Names the running request and no other.
    pub request: String,
    /// The answer being sent carries the notice.
    pub telling: bool,
    /// The last request that was carried out.
    pub done_id: Option<String>,
    /// Files of the document before this one, to remove once that is recorded.
    stale: bool,
    written: Option<SessionManifest>,
    pub dirty: bool,
    pub undo: VecDeque<UndoStep>,
    /// Steps dropped so far because the history exceeded its memory limit.
    pub undo_dropped: u64,
    pub origin: Option<Origin>,
    pub named: BTreeMap<String, NamedSnap>,
    pub next_snap: u64,
    /// History cost of the current round before a named snapshot was taken inside it.
    round_bytes: u64,
    round_start: SnapshotId,
    pub recovery: Option<Value>,
    pub checkpoint: Option<Checkpoint>,
    /// The checkpoint could not be loaded yet: it holds the only copy of the document.
    pub unrestored: bool,
    /// Where the running command moved such a checkpoint, for its reply.
    pub set_aside: Option<PathBuf>,
    pub ckpt_pending: bool,
    ckpt_failed: Option<Instant>,
    /// Warnings of the commands the running script called.
    pub script_warnings: Vec<Value>,
    /// When the last checkpoint was written (or the document opened) and how long it took.
    pub ckpt_written: Instant,
    pub ckpt_cost: Duration,
    /// Document bytes in the last checkpoint.
    ckpt_bytes: u64,
    /// Time the finished rounds took that no checkpoint holds yet.
    pub unsaved_work: Duration,
    pub last_activity: Instant,
    pub created_ms: u64,
    pub next_preview: u64,
    pub next_result: u64,
    /// Set once the executor must stop serving (close, park, SIGTERM).
    pub done: bool,
    /// The command being executed, and the one inside it when that is a script.
    pub running: Vec<&'static str>,
    pub weight: DocWeight,
    manifest_key: Option<ManifestKey>,
    pub history: History,
    _guard: Guard,
}

impl Session {
    pub fn new(
        args: DaemonArgs,
        factory: Arc<dyn BackendFactory>,
        stopping: Arc<AtomicBool>,
        log: Log,
        feed: Arc<Feed>,
    ) -> Self {
        let rt = args.runtime.clone();
        let name = args.session.clone();
        let env = BackendEnv::new(rt.clone(), &name);
        let session_dir = rt.session_dir(&name);
        let guard = Guard::start(&env.memory, &name, &rt.root);
        let files = Arc::new(Journal::new(&session_dir, &env.memory));
        let next_preview = highest_preview_number(&rt.previews_dir(&name)) + 1;
        Self {
            args,
            session_dir,
            rt,
            name,
            factory,
            env,
            log,
            stopping,
            backend: None,
            engine: None,
            kind: None,
            has_doc: false,
            doc_path: None,
            round: 0,
            rev: 0,
            notice: None,
            round_clients: BTreeMap::new(),
            owed: None,
            caller: None,
            files,
            request: String::new(),
            telling: false,
            done_id: None,
            stale: false,
            written: None,
            dirty: false,
            undo: VecDeque::new(),
            undo_dropped: 0,
            origin: None,
            named: BTreeMap::new(),
            next_snap: 1,
            round_bytes: 0,
            round_start: SnapshotId(0),
            recovery: None,
            checkpoint: None,
            unrestored: false,
            set_aside: None,
            ckpt_pending: false,
            ckpt_failed: None,
            script_warnings: Vec::new(),
            ckpt_written: Instant::now(),
            ckpt_bytes: 0,
            unsaved_work: Duration::ZERO,
            ckpt_cost: Duration::ZERO,
            last_activity: Instant::now(),
            created_ms: now_ms(),
            next_preview,
            next_result: 1,
            done: false,
            running: Vec::new(),
            weight: DocWeight::default(),
            manifest_key: None,
            history: History::new(feed),
            _guard: guard,
        }
    }

    // ---- backend plumbing

    pub fn bk(&mut self) -> SumiResult<&mut Box<dyn Backend>> {
        self.backend
            .as_mut()
            .ok_or_else(|| SumiError::invalid_state("no document is open"))
    }

    pub(crate) fn make_backend(&mut self, kind: BackendKind) -> SumiResult<()> {
        let same = self.backend.as_ref().is_some_and(|b| b.kind() == kind);
        if same {
            return Ok(());
        }
        if let Some(mut old) = self.backend.take() {
            if let Err(e) = old.shutdown() {
                self.log.line(&format!("shutting down old backend: {e}"));
            }
            self.forget_document();
        }
        self.backend = Some(self.factory.create(kind, &self.env)?);
        Ok(())
    }

    /// Open `path` in a second host and retire the current one only if that works, so a refused
    /// file does not cost the open document.
    pub(crate) fn open_beside(
        &mut self,
        kind: BackendKind,
        path: &Path,
        strict: bool,
    ) -> SumiResult<DocInfo> {
        let mut new = self.factory.create(kind, &self.env)?;
        let opened = new.start().and_then(|()| {
            if strict {
                new.open_strict(path)
            } else {
                new.open_document(path)
            }
        });
        match opened {
            Ok(info) => {
                if let Some(mut old) = self.backend.replace(new)
                    && let Err(e) = old.shutdown()
                {
                    self.log.line(&format!("shutting down old backend: {e}"));
                }
                self.forget_document();
                Ok(info)
            }
            Err(e) => {
                let _ = new.shutdown();
                Err(e)
            }
        }
    }

    /// Create (or reuse) the backend for `kind` and start its host.
    pub fn ensure_backend(&mut self, kind: BackendKind) -> SumiResult<()> {
        self.make_backend(kind)?;
        self.bk()?.start()
    }

    /// Drop everything that belongs to the current document without touching the backend.
    pub fn forget_document(&mut self) {
        self.has_doc = false;
        self.kind = None;
        self.doc_path = None;
        self.round = 0;
        self.dirty = false;
        self.undo.clear();
        self.undo_dropped = 0;
        self.origin = None;
        self.named.clear();
        self.recovery = None;
        self.checkpoint = None;
        self.ckpt_pending = false;
        if let Some(e) = self.engine.as_mut() {
            e.reset();
        }
    }

    /// A different document replaced the old one: release snapshots held by the backend and
    /// reset round state. Called after the backend has already switched.
    pub fn adopt_document(&mut self, info: &DocInfo) {
        let ids: Vec<SnapshotId> = self
            .undo
            .drain(..)
            .map(|s| s.id)
            .chain(self.named.values().map(|n| n.id))
            .collect();
        self.named.clear();
        if let Some(b) = self.backend.as_mut() {
            for id in ids {
                let _ = b.snapshot_drop(id);
            }
        }
        self.stale = true;
        self.checkpoint = None;
        self.has_doc = true;
        self.kind = Some(info.backend);
        self.doc_path = info.path.clone();
        self.round = 0;
        self.rev += 1;
        self.dirty = false;
        self.undo_dropped = 0;
        self.recovery = None;
        self.history.document(self.rev, (info.width, info.height));
        self.ckpt_pending = true;
        self.ckpt_written = Instant::now();
        self.unsaved_work = Duration::ZERO;
        if let Some(e) = self.engine.as_mut() {
            e.reset();
        }
    }

    pub fn reset_engine(&mut self) {
        if let Some(e) = self.engine.as_mut() {
            e.reset();
        }
    }

    pub fn svg_generation(&mut self) -> Option<u64> {
        self.backend
            .as_mut()
            .and_then(|b| b.svg().map(|s| s.generation()))
    }

    // ---- snapshots and rounds

    pub fn alloc_snapshot(&mut self) -> SumiResult<SnapshotId> {
        let id = SnapshotId(self.next_snap);
        self.next_snap += 1;
        self.bk()?.snapshot_take(id)?;
        Ok(id)
    }

    pub fn drop_snapshot(&mut self, id: SnapshotId) {
        if let Some(b) = self.backend.as_mut()
            && let Err(e) = b.snapshot_drop(id)
        {
            self.log.line(&format!("dropping snapshot {}: {e}", id.0));
        }
    }

    pub fn begin_round(&mut self) -> SumiResult<Pre> {
        for dir in self.written_dirs() {
            disk::require(self.env.memory.disk_headroom(), dir)?;
        }
        self.checkpoint_if_worth_it()?;
        let id = self.alloc_snapshot()?;
        let gen0 = self.svg_generation();
        (self.round_start, self.round_bytes) = (id, 0);
        Ok(Pre {
            id,
            gen0,
            started: Instant::now(),
            dirty: self.dirty,
            origin: self.origin.clone(),
            path: self.doc_path.clone(),
        })
    }

    pub fn generation_changed(&mut self, pre: &Pre) -> bool {
        pre.gen0.is_some() && self.svg_generation() != pre.gen0
    }

    /// Record a successful round: push the pre-snapshot on the undo ring and bump the round, or
    /// drop it when nothing changed.
    pub fn commit_round(&mut self, pre: Pre, mutated: bool, dirty_after: bool) {
        if !mutated {
            self.drop_snapshot(pre.id);
            return;
        }
        // Without a figure the step still counts towards undo_depth.
        self.weigh();
        self.split_round();
        let bytes = self.round_bytes;
        let state = self.history.state;
        self.undo.push_back(UndoStep {
            id: pre.id,
            bytes,
            state,
        });
        while self.undo.len() > self.args.undo_depth {
            self.drop_oldest_step();
        }
        // The step just recorded stays whatever it costs: one undo always works.
        if let Some(limit) = self.undo_limit() {
            for _ in 0..self.steps_to_drop(limit) {
                self.drop_oldest_step();
                self.undo_dropped += 1;
            }
        }
        self.round += 1;
        self.rev += 1;
        let size = (self.weight.width, self.weight.height);
        self.history.round(self.rev, self.round, size);
        self.unsaved_work += pre.started.elapsed();
        self.dirty = dirty_after;
        self.ckpt_pending = true;
        if !dirty_after && let Some(Origin::File(f)) = &mut self.origin {
            (f.round, f.rev) = (self.round, self.rev);
        }
    }

    /// Taking a snapshot starts the backend's count of changed pixels afresh: book what it has
    /// counted so far on the current round, and on a named snapshot taken inside it.
    fn split_round(&mut self) {
        let bytes = self.weight.undo_bytes;
        self.round_bytes += bytes;
        let start = self.round_start;
        if let Some(n) = self
            .named
            .values_mut()
            .filter(|n| n.id > start)
            .max_by_key(|n| n.id)
        {
            n.hold(bytes);
        }
    }

    /// Take a named snapshot, possibly in the middle of a round.
    pub fn name_snapshot(&mut self, name: &str, in_round: bool) -> SumiResult<()> {
        self.weigh();
        let others = self.named_bytes()
            - self
                .named
                .get(name)
                .map_or(0, |n| n.held + self.pinned().get(&n.id).unwrap_or(&0));
        if let Some(limit) = self.undo_limit().filter(|l| others >= *l) {
            return Err(SumiError::new(
                ErrorCode::ResourceLimit,
                format!(
                    "{} named snapshot(s) already hold {} of the {} that history may use",
                    self.named.len(),
                    memory::human(others),
                    memory::human(limit)
                ),
            )
            .with_detail("snapshots", self.named_sizes())
            .with_hint(format!(
                "Nothing was dropped. Delete snapshots you no longer need (largest first: {}), session.save states worth keeping, or raise {}.",
                self.largest_named(),
                memory::UNDO_ENV
            )));
        }
        if in_round {
            self.split_round();
        }
        let full = self.weight.document_bytes;
        let id = self.alloc_snapshot()?;
        let snap = NamedSnap {
            id,
            round: self.round,
            created_unix_ms: now_ms(),
            full,
            held: 0,
            file: None,
            state: self.history.state.filter(|_| !in_round),
        };
        if let Some(old) = self.named.insert(name.to_string(), snap) {
            self.forget_named(&old);
        }
        Ok(())
    }

    pub fn forget_named(&mut self, old: &NamedSnap) {
        self.drop_snapshot(old.id);
        // Its file goes once nothing on record refers to it.
        self.stale |= old.file.is_some();
    }

    /// What each named snapshot would keep alive if the undo steps after it were dropped.
    fn pinned(&self) -> BTreeMap<SnapshotId, u64> {
        let mut room: BTreeMap<SnapshotId, u64> = self
            .named
            .values()
            .map(|n| (n.id, n.full - n.held))
            .collect();
        let mut pinned = BTreeMap::new();
        for step in &self.undo {
            if let Some((id, left)) = room.range_mut(..step.id).next_back() {
                let n = step.bytes.min(*left);
                *left -= n;
                *pinned.entry(*id).or_default() += n;
            }
        }
        pinned
    }

    /// How many of the oldest undo steps to drop to get history within `limit`, or as close as it
    /// gets: pixels a named snapshot holds too are not freed.
    fn steps_to_drop(&self, limit: u64) -> usize {
        let mut left = self.undo_bytes() + self.named.values().map(|n| n.held).sum::<u64>();
        let mut room: BTreeMap<SnapshotId, u64> = self
            .named
            .values()
            .map(|n| (n.id, n.full - n.held))
            .collect();
        let mut drop = 0;
        for (i, step) in self
            .undo
            .iter()
            .enumerate()
            .take(self.undo.len().max(1) - 1)
        {
            if left <= limit {
                break;
            }
            let mut freed = step.bytes;
            if let Some((_, r)) = room.range_mut(..step.id).next_back() {
                let kept = freed.min(*r);
                *r -= kept;
                freed -= kept;
            }
            if freed > 0 {
                left -= freed;
                drop = i + 1;
            }
        }
        drop
    }

    /// What deleting every named snapshot would give back, undo steps aside.
    pub fn named_bytes(&self) -> u64 {
        self.named.values().map(|n| n.held).sum::<u64>() + self.pinned().values().sum::<u64>()
    }

    /// What one named snapshot keeps alive.
    pub fn sizes_of_named(&self) -> BTreeMap<SnapshotId, u64> {
        let pinned = self.pinned();
        self.named
            .values()
            .map(|n| (n.id, n.held + pinned.get(&n.id).unwrap_or(&0)))
            .collect()
    }

    fn named_sizes(&self) -> Value {
        let sizes = self.sizes_of_named();
        self.named
            .iter()
            .map(|(name, n)| (name.clone(), json!(sizes[&n.id])))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }

    fn largest_named(&self) -> String {
        let mut all: Vec<_> = self.named.iter().collect();
        let sizes = self.sizes_of_named();
        all.sort_by_key(|(_, n)| (std::cmp::Reverse(sizes[&n.id]), n.id));
        let names: Vec<&str> = all.iter().take(4).map(|(name, _)| name.as_str()).collect();
        names.join(", ")
    }

    /// Named snapshots are never dropped, so they say early that they add up.
    pub fn named_note(&self) -> Option<String> {
        let limit = self.undo_limit()?;
        let held = self.named_bytes();
        (held > limit / 2).then(|| {
            format!(
                "{} named snapshot(s) hold {} of the {} that history may use, and undo steps give way to them; snapshot.delete those you no longer need (largest first: {})",
                self.named.len(),
                memory::human(held),
                memory::human(limit),
                self.largest_named()
            )
        })
    }

    pub fn weigh(&mut self) {
        self.weight = self
            .backend
            .as_mut()
            .and_then(|b| b.weight().ok())
            .unwrap_or_default();
    }

    fn undo_limit(&self) -> Option<u64> {
        self.env.memory.undo_limit(self.swap_dir())
    }

    /// Where the host keeps pixels that do not fit in memory.
    fn swap_dir(&self) -> Option<&Path> {
        (self.kind == Some(BackendKind::Gimp)).then_some(self.env.host_tmp.as_path())
    }

    /// Where a round writes besides the files it is asked for.
    fn written_dirs(&self) -> Vec<&Path> {
        self.swap_dir()
            .into_iter()
            .chain([self.session_dir.as_path()])
            .collect()
    }

    /// Say so when `e` is what a full disk does.
    pub fn explain_disk(&self, e: SumiError) -> SumiError {
        disk::explain(e, &self.written_dirs())
    }

    fn drop_oldest_step(&mut self) {
        if let Some(old) = self.undo.pop_front() {
            // What it shared with the newest older snapshot is now that one's alone.
            if let Some(n) = self
                .named
                .values_mut()
                .filter(|n| n.id < old.id)
                .max_by_key(|n| n.id)
            {
                n.hold(old.bytes);
            }
            self.drop_snapshot(old.id);
        }
    }

    /// Going back over `step`: what it added stays with the first named snapshot taken after it.
    pub fn forget_undone(&mut self, step: UndoStep) {
        if let Some(n) = self
            .named
            .values_mut()
            .filter(|n| n.id > step.id)
            .min_by_key(|n| n.id)
        {
            n.hold(step.bytes);
        }
        self.drop_snapshot(step.id);
    }

    pub fn undo_bytes(&self) -> u64 {
        self.undo.iter().map(|s| s.bytes).sum()
    }

    /// Why fewer steps than `undo_depth` are left, or None.
    pub fn undo_note(&self) -> Option<String> {
        (self.undo_dropped > 0).then(|| {
            format!(
                "{} older undo step(s) were dropped to keep the history within {}; session.save or snapshot.save states you need, or raise {}",
                self.undo_dropped,
                memory::human(self.undo_limit().unwrap_or(0)),
                memory::UNDO_ENV
            )
        })
    }

    /// The `memory` object of session.info.
    pub fn memory_info(&self) -> Value {
        let m = &self.env.memory;
        let room = m.tightest();
        let host_pid = self.backend.as_ref().and_then(|b| b.host_info().pid);
        let mut v = json!({
            "session_bytes": guard::tree_use(std::process::id()),
            "host_bytes": host_pid.map(guard::process_use),
            "daemon_bytes": guard::process_use(std::process::id()),
            "available_bytes": room.available,
            "limit_bytes": room.limit,
            "limit_is": if room.capped { "cgroup" } else { "machine" },
            "reserve_bytes": room.reserve,
            "session_limit_bytes": m.session_limit,
            "backstop": m.backstop(),
            "document_bytes": self.weight.document_bytes,
            "undo_bytes": self.undo_bytes(),
            "snapshot_bytes": self.named_bytes(),
            "undo_limit_bytes": self.undo_limit(),
            "undo_limit_is": self.env.memory.undo_limit_is(),
            "undo_dropped": self.undo_dropped,
            "swap_dir": self.env.host_tmp,
            "swap_bytes": memory::dir_usage(&self.env.host_tmp),
            "disk": disk::Volume::of(&self.env.host_tmp).map(|v| v.info()),
        });
        let mut warnings = memory::warnings(m, &self.rt, &self.env.host_tmp);
        warnings.extend(self.undo_note());
        warnings.extend(self.named_note());
        warnings.extend(self.tight_memory());
        if !warnings.is_empty() {
            v["warnings"] = json!(warnings);
        }
        v
    }

    /// A warning while there is still time to act: less than another reserve before sumi has to
    /// stop something.
    pub fn tight_memory(&self) -> Option<String> {
        let m = &self.env.memory;
        let used = guard::tree_use(std::process::id());
        let room = m.tightest();
        let left = room
            .headroom()
            .min(m.session_limit.map_or(u64::MAX, |l| l.saturating_sub(used)));
        (m.guarded() && left < room.reserve && used > room.reserve / 2).then(|| {
            format!(
                "memory is getting short: this session uses {} and may take about {} more before sumi has to stop its work; save, then drop layers you no longer need or close other sessions",
                memory::human(used),
                memory::human(left)
            )
        })
    }

    pub fn explain_memory(&self, err: SumiError) -> SumiError {
        let d = &err.details["memory"];
        let n = |k: &str| d[k].as_u64().unwrap_or(0);
        if d["guard"] == "off" {
            let command = self.running.join(" > ");
            let message = format!("{}. Command: {command}.", err.message);
            let hint = format!(
                "Do it on a smaller area or layer, or in parts. Without {}=off sumi stops a step like this before the machine goes short.",
                memory::RESERVE_ENV
            );
            return SumiError { message, ..err }
                .with_detail("command", json!(command))
                .with_hint(hint);
        }
        let (used, grown) = (n("session_bytes"), n("command_bytes"));
        let others = d["other_sessions"].as_array().cloned().unwrap_or_default();
        let held: u64 = others.iter().filter_map(|o| o["bytes"].as_u64()).sum();
        let idle = d["while_idle"] == true;
        let command = if idle {
            String::new()
        } else {
            self.running.join(" > ")
        };
        let w = &self.weight;
        let doc = json!({
            "width": w.width, "height": w.height, "layers": w.layers,
            "bytes": w.document_bytes, "undo_steps": self.undo.len(), "undo_bytes": self.undo_bytes(),
        });
        let mut hint = Vec::new();
        if command.ends_with("doc.export") && self.kind == Some(BackendKind::Inkscape) {
            hint.push("Export at a lower dpi or pixel size: masks, filters and PNGs take memory by the square of it. clip-path or gradient stop-opacity costs none where a mask does.".into());
        } else if !command.is_empty() && grown > used / 2 {
            hint.push(format!(
                "This step alone took {}: do it on a smaller area or layer, with a smaller radius, or in parts.",
                memory::human(grown)
            ));
        } else {
            hint.push(
                "Crop layers to their content, merge finished ones, or work at a smaller size."
                    .into(),
            );
        }
        if held > used / 2 {
            let names: Vec<&str> = others
                .iter()
                .take(4)
                .filter_map(|o| o["name"].as_str())
                .collect();
            hint.push(format!(
                "Other sumi sessions hold {} ({}): closing those you do not need makes room.",
                memory::human(held),
                names.join(", ")
            ));
        }
        let (n_else, b_else) = (
            d["other_runtimes"]["sessions"].as_u64().unwrap_or(0),
            d["other_runtimes"]["bytes"].as_u64().unwrap_or(0),
        );
        if b_else > used / 2 {
            hint.push(format!(
                "{n_else} sumi session(s) that are not yours hold {} more; they may finish soon, so trying again later can help.",
                memory::human(b_else)
            ));
        }
        let cache = (self.env.memory.state.cache()).min(w.document_bytes + self.undo_bytes());
        if self.kind == Some(BackendKind::Gimp) && cache > used / 4 {
            hint.push("GIMP was restarted to keep half as many pixels in memory and the rest in its swap file, so trying the step once more is reasonable.".into());
        }
        if d["cause"] == "session_limit" {
            hint.push(format!("Or raise {}.", memory::MEMORY_ENV));
        }
        let size = match w.layers {
            _ if w.width == 0.0 => "no document yet".to_string(),
            Some(l) => format!(
                "{}x{} with {l} layer(s), {} of pixels, {} undo step(s)",
                w.width,
                w.height,
                memory::human(w.document_bytes),
                self.undo.len()
            ),
            None => format!(
                "{}x{}, {} of SVG, {} undo step(s)",
                w.width,
                w.height,
                memory::human(w.document_bytes),
                self.undo.len()
            ),
        };
        let mut err = err;
        err.message = format!(
            "{}. Command: {}. Document: {size}.",
            err.message,
            if command.is_empty() {
                "none (the session was idle; this call was not executed)"
            } else {
                &command
            }
        );
        let hint = hint.join(" ");
        err.with_detail("command", json!(command))
            .with_detail("document", doc)
            .with_hint(hint)
    }

    /// Restore the pre-round state after a failed round and tag the error.
    pub fn abort_round(&mut self, pre: Pre, err: SumiError) -> SumiError {
        self.files.restore();
        // A file the round saved has been put back, and is not the document's any more.
        self.origin = pre.origin.clone();
        self.doc_path = pre.path.clone();
        if err.code == ErrorCode::HostCrashed {
            if !self.survives_crash() {
                return err;
            }
            let err = self.handle_crash(err);
            return match self.restore_and_drop(pre) {
                Ok(()) => err.with_detail("rolled_back", json!(true)),
                Err(e) => err.with_detail("restore_error", json!(e)),
            };
        }
        match self.restore_and_drop(pre) {
            Ok(()) => err.with_detail("rolled_back", json!(true)),
            Err(e) if e.code == ErrorCode::HostCrashed => e,
            Err(e) => SumiError::host(format!(
                "{} failed and the pre-round state could not be restored: {}",
                err.code, e.message
            ))
            .with_details(json!({"rolled_back": false, "original_error": err, "restore_error": e})),
        }
    }

    pub fn restore_and_drop(&mut self, pre: Pre) -> SumiResult<()> {
        let bk = self.bk()?;
        // First: the document's relative links are read from its folder.
        bk.set_document_path(pre.path);
        let info = bk.snapshot_restore(pre.id)?;
        self.doc_path = info.path;
        self.dirty = pre.dirty;
        self.origin = pre.origin;
        self.drop_snapshot(pre.id);
        self.reset_engine();
        Ok(())
    }

    // ---- crash recovery

    fn survives_crash(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| b.survives_crash())
    }

    /// The document and its history are in sumi: only the host has to come back.
    fn handle_harmless_crash(&mut self, err: SumiError) -> SumiError {
        let restarted = self.backend.as_mut().map(|b| b.recover(None));
        if let Some(Err(e)) = &restarted {
            self.log.line(&format!("restarting the host failed: {e}"));
        }
        self.log.line("host crashed; document and history kept");
        let kept = "The document and its undo history are intact.";
        let hint = match err.fix_hint.clone() {
            Some(h) if err.details["reason"] == "memory" => {
                format!("{h} {kept}")
            }
            _ => format!("{kept} A step that kills Inkscape again needs a different approach."),
        };
        err.with_detail("recovered", json!(true))
            .with_detail("recovered_round", json!(self.round))
            .with_detail("lost_rounds", json!(0))
            .with_hint(hint)
    }

    /// The host died during a request: restart it from the last checkpoint and describe the
    /// outcome on the error. Snapshots and undo history are gone either way.
    pub fn handle_crash(&mut self, err: SumiError) -> SumiError {
        if err.details.get("recovered_round").is_some() {
            return err;
        }
        let by_memory = err.details["reason"] == "memory";
        let err = if by_memory {
            self.env.memory.state.shrink_cache();
            self.explain_memory(err)
        } else {
            self.explain_disk(err)
        };
        if self.survives_crash() {
            return self.handle_harmless_crash(err);
        }
        let (had_doc, kept_snaps) = (self.has_doc, self.kept_snapshots());
        self.undo.clear();
        self.named.clear();
        self.reset_engine();
        let (reached, rounds) = (self.rev, self.round);
        let sources = if had_doc { self.sources() } else { Vec::new() };
        let ckpt = self.checkpoint.clone().filter(|c| c.path.is_file());
        self.has_doc = false;
        self.ckpt_pending = false;
        let outcome = if had_doc {
            self.bring_back(&sources)
        } else {
            self.load(None).map(|_| None)
        };
        if let Err(e) = &outcome {
            self.log.line(&format!("recovery after crash failed: {e}"));
        }
        let back = outcome.ok().flatten();
        let snapshots = match &back {
            Some(_) => self.load_snapshots(&kept_snaps),
            None => kept_snaps.len(),
        };
        self.unrestored = had_doc && back.is_none() && ckpt.is_some();
        let kept = ckpt.as_ref().filter(|_| self.unrestored);
        let lost = match (&back, kept) {
            (Some(s), _) => reached.saturating_sub(s.at().1),
            (None, Some(c)) => reached.saturating_sub(c.rev),
            (None, None) => rounds,
        };
        if let Some(s) = &back {
            self.recovery = Some(recovery_info("crashed", s, lost));
        } else if let Some(c) = kept {
            (self.round, self.rev, self.dirty) = (c.round, c.rev, c.dirty);
        } else {
            (self.round, self.dirty, self.doc_path) = (0, false, None);
        }
        self.log.line(&format!(
            "host crashed (had_doc={had_doc}); recovered={}; lost={lost}",
            back.is_some()
        ));
        let mut err = err
            .with_detail("recovered", json!(back.is_some()))
            .with_detail("recovered_round", json!(back.as_ref().map(|s| s.at().0)))
            .with_detail("lost_rounds", json!(lost));
        if let Some(c) = kept {
            err = err.with_detail("checkpoint", json!(c.path));
        }
        let state = self.where_things_stand(back.as_ref(), kept, lost, snapshots);
        self.weigh();
        // A stop explains itself: what to change comes before where things stand.
        let known = matches!(err.details["reason"].as_str(), Some("memory" | "disk"));
        let why = known.then(|| err.fix_hint.clone()).flatten();
        let err = err.with_hint(match why {
            Some(w) => format!("{w} {state}"),
            None => state,
        });
        // Until somebody has read it.
        if had_doc && (lost > 0 || snapshots > 0 || back.is_none()) {
            self.notice = Some(err.clone());
        }
        let from = if back.is_some() || kept.is_some() {
            reached.saturating_sub(lost)
        } else {
            0
        };
        self.owe_loss(from, reached, &err);
        err
    }

    /// What can bring the document back, the latest state first.
    fn sources(&self) -> Vec<Source> {
        let mut all: Vec<Source> = self
            .checkpoint
            .clone()
            .filter(|c| c.path.is_file())
            .map(Source::Checkpoint)
            .into_iter()
            .chain(
                self.origin
                    .clone()
                    .filter(|o| o.rev().is_some())
                    .map(Source::Origin),
            )
            .collect();
        // Of two that hold the same state, the file also tells where it belongs.
        all.sort_by_key(|s| {
            let file = matches!(s, Source::Origin(Origin::File(_)));
            std::cmp::Reverse((s.at().1, file))
        });
        all
    }

    /// Load the first source that can be and take its state on.
    fn bring_back(&mut self, sources: &[Source]) -> SumiResult<Option<Source>> {
        if sources.is_empty() {
            self.load(None)?;
        }
        let mut failed = None;
        let mut kept = 0;
        for s in sources {
            // Going on from something older would overwrite the checkpoint that did not load.
            if s.at().1 < kept {
                break;
            }
            let path = self.doc_path.clone();
            match self.load(Some(s)) {
                Ok(Some(info)) => {
                    self.doc_path = info.path;
                    let (round, rev, dirty) = s.at();
                    let size = (info.width, info.height);
                    self.history.recovered(rev, self.rev, round, size);
                    if rev == self.rev && path != self.doc_path {
                        // Saved elsewhere since this was written.
                        if let Some(b) = self.backend.as_mut() {
                            b.set_document_path(path.clone());
                        }
                        self.doc_path = path;
                    }
                    (self.round, self.rev, self.dirty) = (round, rev, dirty);
                    // States after this one are gone, and their numbers get used again.
                    if matches!(&self.origin, Some(o) if o.rev().is_none_or(|r| r > rev)) {
                        self.origin = None;
                    }
                    self.has_doc = true;
                    self.unrestored = false;
                    self.kind = Some(info.backend);
                    self.ckpt_pending = !matches!(s, Source::Checkpoint(_));
                    return Ok(Some(s.clone()));
                }
                Ok(None) => {}
                Err(e) => {
                    self.log.line(&format!("{s:?} did not load: {e}"));
                    failed = Some(e);
                    if let Source::Checkpoint(c) = s {
                        kept = c.rev;
                    }
                }
            }
        }
        failed.map_or(Ok(None), Err)
    }

    /// One sentence or two on what the session holds now.
    fn where_things_stand(
        &self,
        back: Option<&Source>,
        kept: Option<&Checkpoint>,
        lost: u64,
        snapshots: usize,
    ) -> String {
        let gone = match snapshots {
            0 => "The undo history is gone.".to_string(),
            n => format!("The undo history and {n} named snapshot(s) are gone."),
        };
        let rounds = if lost == 0 {
            "no finished round was lost".to_string()
        } else {
            format!("{lost} later round(s) are lost and need redoing")
        };
        match (back, kept) {
            (Some(Source::Checkpoint(c)), _) => format!(
                "The document is back as it was after round {}, the last checkpoint: {rounds}. {gone}",
                c.round
            ),
            (Some(Source::Origin(Origin::File(f))), _) => format!(
                "The document was reopened from {}, which holds round {}: {rounds}. {gone}",
                f.path.display(),
                f.round
            ),
            (Some(Source::Origin(Origin::New(..))), _) if lost == 0 => {
                "The document is back as it was created: nothing was lost.".to_string()
            }
            (Some(Source::Origin(Origin::New(..))), _) => format!(
                "There was no checkpoint yet, so the document is back as it was created: {rounds}. {gone}"
            ),
            (None, Some(c)) => self.unrestored_hint(c, lost),
            (None, None) => match &self.origin {
                Some(Origin::File(f)) => format!(
                    "The session has no document now: reopen {} with session.open.",
                    f.path.display()
                ),
                _ => format!(
                    "The session has no document now and it was never saved ({rounds}): start over with session.new."
                ),
            },
        }
    }

    /// Before opening another file over a document that takes a good part of GIMP's memory: start
    /// a fresh GIMP, as old and new together may not fit. Returns whether it did.
    pub fn release_large_document(&mut self, restart: bool) -> SumiResult<bool> {
        let held = self.weight.document_bytes
            + self.undo_bytes()
            + self.named.values().map(|n| n.held).sum::<u64>();
        if !self.has_doc
            || self.kind != Some(BackendKind::Gimp)
            || (!restart && held < self.env.memory.state.cache() / 4)
        {
            return Ok(false);
        }
        if self.checkpoint.is_none() || self.ckpt_pending {
            self.write_checkpoint()?;
        }
        self.undo.clear();
        self.named.clear();
        self.reset_engine();
        self.log
            .line("restarting GIMP to release a large document or change how it starts");
        self.bk()?.recover(None)?;
        Ok(true)
    }

    /// The other file did not open: bring back the document that made room for it.
    pub fn reload_released(&mut self, err: SumiError) -> SumiError {
        let ckpt = self.checkpoint.clone();
        match self.load(ckpt.clone().map(Source::Checkpoint).as_ref()) {
            Ok(_) => {
                let hint = format!(
                    "{} The previous document is still open, but its undo history and named snapshots are gone: it was put aside to make room.",
                    err.fix_hint.clone().unwrap_or_default()
                );
                err.with_hint(hint.trim())
            }
            Err(e) => {
                (self.has_doc, self.unrestored) = (false, true);
                let hint = ckpt.map(|c| self.unrestored_hint(&c, 0));
                let err = err.with_detail("restore_error", json!(e));
                match hint {
                    Some(h) => err.with_hint(h),
                    None => err,
                }
            }
        }
    }

    /// Start the host again and load `source`. A host that dies again while loading gets another
    /// chance, with a smaller tile cache.
    fn load(&mut self, source: Option<&Source>) -> SumiResult<Option<DocInfo>> {
        let mut tries = 3;
        loop {
            let r = match (self.backend.as_mut(), source) {
                (None, _) => Ok(None),
                (Some(b), None) => b.recover(None),
                (Some(b), Some(Source::Checkpoint(c))) => b.recover(Some(&c.path)),
                (Some(b), Some(Source::Origin(o))) => b.recover(None).and_then(|_| match o {
                    Origin::New(req, _) => b.new_document(req).map(Some),
                    Origin::File(f) => b.open_document(&f.path).map(Some),
                }),
            };
            tries -= 1;
            match r {
                Err(e) if tries > 0 => {
                    self.log.line(&format!("loading the document failed: {e}"));
                    self.env.memory.state.shrink_cache();
                }
                r => return r,
            }
        }
    }

    fn unrestored_hint(&self, c: &Checkpoint, lost: u64) -> String {
        let lost = match lost {
            0 => String::new(),
            n => format!(" {n} later round(s) are lost."),
        };
        format!(
            "Loading the checkpoint failed too, so the session has no document for now, but its checkpoint, written after round {}, is kept: {}.{lost} Any next command tries again; session.new, session.open and session.close move it to {} first. With more memory or disk free, session.open can read it there.",
            c.round,
            c.path.display(),
            self.rt.unrestored_path(&self.name, &c.path).display()
        )
    }

    /// Before each command: bring back a document that could not be loaded earlier, or keep its
    /// checkpoint out of the way of a new one.
    pub fn settle_unrestored(&mut self, cmd: &str) -> SumiResult<()> {
        let Some(c) = self.checkpoint.clone().filter(|_| self.unrestored) else {
            return Ok(());
        };
        if matches!(cmd, "session.new" | "session.open" | "session.close") {
            let to = self.rt.set_aside(&self.name, &c.path)?;
            self.log.line(&format!(
                "kept the unrestored checkpoint as {}",
                to.display()
            ));
            self.checkpoint = None;
            self.unrestored = false;
            self.set_aside = Some(to);
            return Ok(());
        }
        let source = Source::Checkpoint(c.clone());
        match self.bring_back(std::slice::from_ref(&source)) {
            Ok(Some(_)) => {
                self.recovery = Some(recovery_info("crashed", &source, 0));
                Ok(())
            }
            r => {
                let why = r.err().map_or_else(|| "it is empty".into(), |e| e.message);
                Err(SumiError::host_crashed(format!(
                    "{cmd} did not run: the document could not be restored from its checkpoint: {why}"
                ))
                .with_detail("recovered", json!(false))
                .with_detail("recovered_round", Value::Null)
                .with_detail("checkpoint", json!(c.path))
                .with_hint(self.unrestored_hint(&c, 0)))
            }
        }
    }

    // ---- checkpoints and manifest

    fn checkpoint_paths(&self) -> Option<(PathBuf, PathBuf)> {
        let kind = self.kind?;
        let fin = self.rt.checkpoint_path(&self.name, kind);
        let ext = fin.extension()?.to_string_lossy().to_string();
        let tmp = self.session_dir.join(format!("checkpoint-new.{ext}"));
        Some((tmp, fin))
    }

    pub fn write_checkpoint(&mut self) -> SumiResult<()> {
        if !self.has_doc {
            return Ok(());
        }
        let Some((tmp, fin)) = self.checkpoint_paths() else {
            return Ok(());
        };
        let started = Instant::now();
        if let Err(e) = self.bk()?.checkpoint_write(&tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        // Announced first: whoever finds the file knows what it holds.
        if let Some(mut m) = self.written.clone() {
            m.checkpoint = Some(fin.clone());
            m.next = Some(NextCheckpoint::new(&tmp, self.round, self.rev, self.dirty));
            m.write_atomic(&self.rt.manifest_path(&self.name))?;
            self.written = Some(m);
            self.manifest_key = None;
        }
        let meta = |p: &Path| PathBuf::from(format!("{}.meta.json", p.display()));
        sumi_core::sys::replace(&tmp, &fin)?;
        if meta(&tmp).is_file() {
            sumi_core::sys::replace(meta(&tmp), meta(&fin))?;
        } else {
            let _ = std::fs::remove_file(meta(&fin));
        }
        self.ckpt_failed = None;
        self.ckpt_cost = started.elapsed();
        self.ckpt_written = Instant::now();
        self.ckpt_bytes = self.weight.document_bytes;
        self.unsaved_work = Duration::ZERO;
        self.checkpoint = Some(Checkpoint {
            path: fin,
            round: self.round,
            rev: self.rev,
            dirty: self.dirty,
        });
        self.ckpt_pending = false;
        Ok(())
    }

    /// A document that lives in the daemon dies with it, so it is written after every round as
    /// long as that takes next to no time. Any document that grew is written before the answer:
    /// writing it may be what it does not survive, and then the round that grew it is the one
    /// that has to say so.
    pub fn checkpoint_at_once(&mut self) {
        const GREW: f64 = 1.25;
        const NEXT_TO_NOTHING: Duration = Duration::from_millis(30);
        if !self.ckpt_pending || !self.has_doc {
            return;
        }
        let growth = self.weight.document_bytes as f64 / self.ckpt_bytes.max(1) as f64;
        if !self.survives_crash() {
            if self.kind == Some(BackendKind::Gimp) && growth > GREW {
                self.run_checkpoint("grown");
            }
            return;
        }
        let cost = self.ckpt_cost.mul_f64(growth.clamp(1.0, 100.0));
        if self.checkpoint.is_none()
            || cost < NEXT_TO_NOTHING
            || growth > GREW
            || self.ckpt_written.elapsed() > cost * 20
        {
            self.run_checkpoint("round");
        }
    }

    pub fn remove_checkpoint_files(&mut self) {
        for kind in [BackendKind::Gimp, BackendKind::Inkscape] {
            let p = self.rt.checkpoint_path(&self.name, kind);
            if self.checkpoint.as_ref().is_some_and(|c| c.path == p) {
                continue;
            }
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(format!("{}.meta.json", p.display()));
        }
    }

    fn manifest(&self, state: SessionState) -> SessionManifest {
        SessionManifest {
            name: self.name.clone(),
            state,
            pid: (state == SessionState::Running).then(std::process::id),
            protocol: sumi_protocol::PROTOCOL_VERSION,
            build: build_id(),
            backend: self.kind,
            doc_path: self.doc_path.clone(),
            unrestored: self.unrestored,
            dirty: self.dirty,
            round: self.round,
            checkpoint: self.checkpoint.as_ref().map(|c| c.path.clone()),
            checkpoint_round: self.checkpoint.as_ref().map(|c| c.round),
            checkpoint_dirty: self.checkpoint.as_ref().map(|c| c.dirty),
            checkpoint_rev: self.checkpoint.as_ref().map_or(0, |c| c.rev),
            next: None,
            saved: match &self.origin {
                Some(Origin::File(f)) => Some(f.clone()),
                _ => None,
            },
            created_as: match &self.origin {
                Some(Origin::New(d, rev)) => Some((d.clone(), *rev)),
                _ => None,
            },
            document: self.has_doc || self.unrestored,
            rev: self.rev,
            named: self.kept_snapshots(),
            notice: self.notice.clone(),
            round_clients: self.round_clients.clone(),
            owed: self.owed.clone(),
            done: self.done_id.clone(),
            reproducible: self.env.reproducible.load(Ordering::Relaxed),
            created_unix_ms: self.created_ms,
            last_used_unix_ms: now_ms(),
        }
    }

    pub fn write_manifest(&mut self, state: SessionState) -> SumiResult<()> {
        let m = self.manifest(state);
        self.manifest_key = None;
        m.write_atomic(&self.rt.manifest_path(&self.name))
            .inspect_err(|e| self.log.line(&format!("writing manifest: {e}")))?;
        self.written = Some(m);
        Ok(())
    }

    /// Rewrite the running manifest when something it records changed.
    pub fn sync_manifest(&mut self) -> SumiResult<()> {
        let key = (
            self.kind,
            self.doc_path.clone(),
            self.dirty,
            self.round,
            self.checkpoint.as_ref().map(|c| c.rev),
            self.unrestored,
            self.rev,
            self.notice.is_some(),
            self.done_id.clone(),
        );
        if self.manifest_key.as_ref() == Some(&key) {
            return Ok(());
        }
        self.write_manifest(SessionState::Running)?;
        self.manifest_key = Some(key);
        if std::mem::take(&mut self.stale) {
            self.remove_checkpoint_files();
            self.remove_kept_snapshots();
        }
        Ok(())
    }

    fn kept_snapshots(&self) -> Vec<KeptSnapshot> {
        self.named
            .iter()
            .map(|(name, n)| KeptSnapshot {
                name: name.clone(),
                round: n.round,
                created_unix_ms: n.created_unix_ms,
                bytes: n.full,
                file: n.file.clone(),
                state: n.state,
            })
            .collect()
    }

    fn remove_kept_snapshots(&mut self) {
        for e in std::fs::read_dir(&self.session_dir)
            .into_iter()
            .flatten()
            .flatten()
        {
            let used = self
                .named
                .values()
                .any(|n| n.file.as_deref() == Some(&e.path()));
            if !used && e.file_name().to_string_lossy().starts_with("named-") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Before the host ends in an orderly way: snapshots somebody named are not ours to drop.
    fn keep_snapshots(&mut self) {
        let Some(ext) = self
            .checkpoint_paths()
            .and_then(|(_, p)| Some(p.extension()?.to_string_lossy().to_string()))
        else {
            return;
        };
        for name in self.named.keys().cloned().collect::<Vec<_>>() {
            let (id, written) = (self.named[&name].id, self.named[&name].file.is_some());
            if written {
                continue;
            }
            let path = (0..)
                .map(|n| self.session_dir.join(format!("named-{n}.{ext}")))
                .find(|p| !p.exists())
                .unwrap_or_default();
            let r = self.bk().and_then(|b| b.snapshot_write(id, &path));
            match r {
                Ok(()) => {
                    if let Some(n) = self.named.get_mut(&name) {
                        n.file = Some(path);
                    }
                }
                Err(e) => self.log.line(&format!("keeping snapshot '{name}': {e}")),
            }
        }
    }

    /// Returns how many could not be brought back.
    fn load_snapshots(&mut self, kept: &[KeptSnapshot]) -> usize {
        let mut missing = 0;
        for k in kept {
            let id = SnapshotId(self.next_snap);
            self.next_snap += 1;
            let loaded = match &k.file {
                Some(f) => self.bk().and_then(|b| b.snapshot_load(id, f)),
                None => Err(SumiError::not_found("it was never written")),
            };
            if let Err(e) = loaded {
                self.log.line(&format!("snapshot '{}': {e}", k.name));
                missing += 1;
                continue;
            }
            self.named.insert(
                k.name.clone(),
                NamedSnap {
                    id,
                    round: k.round,
                    created_unix_ms: k.created_unix_ms,
                    full: k.bytes,
                    held: k.bytes,
                    file: k.file.clone(),
                    state: k.state,
                },
            );
        }
        missing
    }

    // ---- startup, parking, closing

    /// Pick up where a previous daemon left off (parked, or died with a checkpoint on disk).
    pub fn init_from_manifest(&mut self) {
        let path = self.rt.manifest_path(&self.name);
        let m = match SessionManifest::read(&path) {
            Ok(m) => m,
            Err(e) => {
                if path.exists() {
                    self.log.line(&format!("unreadable manifest: {e}"));
                    let kept = self.keep_unknown_checkpoints(None);
                    self.notice = Some(
                        SumiError::host_crashed(format!(
                            "the record of session '{}' cannot be read, so what it held is unknown: {}",
                            self.name, e.message
                        ))
                        .with_detail("reason", json!("daemon"))
                        .with_detail("recovered", json!(false))
                        .with_detail("unrestored", json!(kept))
                        .with_hint("The session has no document now. Checkpoints that were there are kept under details.unrestored and open with session.open; otherwise reopen your own file or start over with session.new."),
                    );
                }
                let _ = self.write_manifest(SessionState::Running);
                return;
            }
        };
        self.created_ms = m.created_unix_ms;
        self.rev = m.rev;
        self.done_id = m.done.clone();
        self.notice = m.notice.clone();
        (self.round_clients, self.owed) = (m.round_clients.clone(), m.owed.clone());
        for f in Journal::recover(&self.session_dir, m.done.as_deref()) {
            self.log.line(&format!("put back {}", f.display()));
        }
        sweep_scratch(
            &self.rt.scratch_dir(&self.name),
            m.last_used_unix_ms,
            now_ms(),
        );
        let ckpt = m.checkpoint_now();
        self.keep_unknown_checkpoints(ckpt.as_ref());
        // What a GIMP that died while writing left behind.
        for e in std::fs::read_dir(&self.session_dir)
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(".goutputstream-") || name.starts_with("checkpoint-new") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let Some(kind) = m.backend.filter(|_| m.document || ckpt.is_some()) else {
            let _ = self.write_manifest(SessionState::Running);
            return;
        };
        // Everything the last daemon knew stays on record until this one can do better: it may be
        // killed at any point from here on.
        (self.kind, self.round, self.dirty) = (Some(kind), m.round, m.dirty);
        self.doc_path = m.doc_path.clone();
        self.env
            .reproducible
            .store(m.reproducible, Ordering::Relaxed);
        self.checkpoint = ckpt;
        self.origin = match (&m.saved, &m.created_as) {
            (Some(f), _) => Some(Origin::File(f.clone())),
            (None, Some((d, rev))) => Some(Origin::New(d.clone(), *rev)),
            _ => None,
        };
        self.unrestored = true;
        let mut keep = self.manifest(SessionState::Running);
        keep.named = m.named.clone();
        keep.document = true;
        if let Err(e) = keep.write_atomic(&self.rt.manifest_path(&self.name)) {
            self.log.line(&format!("writing manifest: {e}"));
        }
        self.written = Some(keep);

        let sources = self.sources();
        let back = self
            .make_backend(kind)
            .and_then(|()| self.bring_back(&sources));
        if let Err(e) = &back {
            self.log.line(&format!("restoring the session failed: {e}"));
        }
        let back = back.ok().flatten();
        let parked = m.state == SessionState::Parked;
        let snapshots = if back.is_some() {
            self.weigh();
            self.load_snapshots(&m.named)
        } else {
            m.named.len()
        };
        let kept = self.checkpoint.clone().filter(|_| back.is_none());
        self.unrestored = kept.is_some();
        let lost = match (&back, &kept) {
            (Some(s), _) => m.rev.saturating_sub(s.at().1),
            (None, Some(c)) => m.rev.saturating_sub(c.rev),
            (None, None) => m.round,
        };
        if let Some(s) = &back {
            self.recovery = Some(recovery_info(
                if parked { "parked" } else { "crashed" },
                s,
                lost,
            ));
            self.log
                .line(&format!("restored at round {} ({lost} lost)", s.at().0));
        } else if let Some(c) = &kept {
            (self.round, self.rev, self.dirty) = (c.round, c.rev, c.dirty);
        }
        if lost > 0 || snapshots > 0 || back.is_none() {
            let state = self.where_things_stand(back.as_ref(), kept.as_ref(), lost, snapshots);
            let before = self.notice.take();
            let lost = lost
                + before
                    .as_ref()
                    .and_then(|n| n.details["lost_rounds"].as_u64())
                    .unwrap_or(0);
            let mut n = SumiError::host_crashed(match parked {
                true => "the parked session could not be brought back whole".to_string(),
                false => "sumi's daemon for this session was killed after your last command".into(),
            })
            .with_detail("reason", json!("daemon"))
            .with_detail("recovered", json!(back.is_some()))
            .with_detail("recovered_round", json!(back.as_ref().map(|s| s.at().0)))
            .with_detail("lost_rounds", json!(lost))
            .with_detail("lost_snapshots", json!(snapshots));
            if let Some(c) = &kept {
                n = n.with_detail("checkpoint", json!(c.path));
            }
            let earlier = before
                .map(|b| format!(" Before that: {}", b.message))
                .unwrap_or_default();
            let n = n.with_hint(format!("{state}{earlier}"));
            let from = if back.is_some() || kept.is_some() {
                m.rev.saturating_sub(lost)
            } else {
                0
            };
            self.owe_loss(from, m.rev, &n);
            self.notice = Some(n);
        }
        if back.is_none() && kept.is_none() {
            (self.round, self.dirty, self.doc_path) = (0, false, None);
            self.origin = None;
        }
        let _ = self.write_manifest(SessionState::Running);
    }

    /// A checkpoint no record refers to: better an unexplained file than a lost one.
    fn keep_unknown_checkpoints(&mut self, known: Option<&Checkpoint>) -> Vec<PathBuf> {
        let mut kept = Vec::new();
        for kind in [BackendKind::Gimp, BackendKind::Inkscape] {
            let p = self.rt.checkpoint_path(&self.name, kind);
            if !p.is_file() || known.is_some_and(|c| c.path == p) {
                continue;
            }
            match self.rt.set_aside(&self.name, &p) {
                Ok(to) => {
                    self.log
                        .line(&format!("unknown checkpoint: {}", to.display()));
                    kept.push(to);
                }
                Err(e) => self.log.line(&format!("{}: {e}", p.display())),
            }
        }
        kept
    }

    /// Rounds after `from` up to `reached` are gone: whoever made them is owed the news.
    fn owe_loss(&mut self, from: u64, reached: u64, n: &SumiError) {
        let gone = self.round_clients.split_off(&(from + 1));
        let owners: BTreeSet<String> = gone
            .into_iter()
            .filter(|(rev, _)| *rev <= reached)
            .map(|(_, c)| c)
            .collect();
        if owners.is_empty() {
            return;
        }
        let mut to = self.owed.take().map(|o| o.1).unwrap_or_default();
        to.extend(owners);
        self.owed = Some((n.clone(), to));
    }

    /// A named client made the round that is now at `rev`.
    pub fn record_round(&mut self, rev: u64) {
        let Some(c) = self.caller.clone() else {
            return;
        };
        self.round_clients.insert(rev, c);
        let at = self.checkpoint.as_ref().map_or(0, |c| c.rev);
        self.round_clients.retain(|r, _| *r > at);
        while self.round_clients.len() > 10_000 {
            self.round_clients.pop_first();
        }
    }

    /// The caller has been told (by this reply): it is owed nothing more.
    pub fn told_caller(&mut self) {
        let Some(c) = self.caller.as_ref() else {
            return;
        };
        if let Some((_, to)) = self.owed.as_mut()
            && to.remove(c)
        {
            if to.is_empty() {
                self.owed = None;
            }
            let _ = self.sync_manifest();
        }
    }

    /// The loss this caller made rounds of and has not heard of.
    pub fn owed_to_caller(&self) -> Option<SumiError> {
        let c = self.caller.as_ref()?;
        self.owed
            .as_ref()
            .filter(|(_, to)| to.contains(c))
            .map(|(n, _)| n.clone())
    }

    /// The reply that carried the notice has reached its reader.
    pub fn notice_told(&mut self) {
        if self.notice.take().is_some() {
            let _ = self.sync_manifest();
        }
    }

    /// Why history may be missing although nobody cleared it.
    pub fn history_note(&self) -> Option<String> {
        let r = self.recovery.as_ref()?;
        let what = if r["from"] == "parked" {
            "the session was parked after being idle and woken again"
        } else {
            "the session was restored after a crash"
        };
        Some(format!(
            "{} gone because {what} (at round {}).",
            if self.named.is_empty() {
                "Undo history and named snapshots are"
            } else {
                "Undo history is"
            },
            r["round"]
        ))
    }

    /// Called after a request was answered: a client that never pauses for [`CHECKPOINT_IDLE`] would
    /// otherwise lose everything to a crash. Spends at most about 5% of the time on it.
    pub fn checkpoint_if_busy(&mut self) {
        if self.done || !self.ckpt_pending || !self.has_doc {
            return;
        }
        if self.ckpt_written.elapsed() >= CHECKPOINT_BUSY.max(self.ckpt_cost * 20) {
            self.run_checkpoint("busy");
        }
    }

    /// Before a round that may take GIMP down with it. Unless writing a checkpoint takes long, it is
    /// written when finished work would be lost; a slow one once that work took twice as long.
    fn checkpoint_if_worth_it(&mut self) -> SumiResult<()> {
        if self.kind != Some(BackendKind::Gimp)
            || !self.ckpt_pending
            || !self.has_doc
            || self.unsaved_work.is_zero()
        {
            return Ok(());
        }
        let growth = self.weight.document_bytes as f64 / self.ckpt_bytes.max(1) as f64;
        let cost = self.ckpt_cost.mul_f64(growth.clamp(1.0, 100.0));
        // What the first one costs is not known until it is written.
        if self.checkpoint.is_some() && cost > CHECKPOINT_CHEAP && self.unsaved_work < cost * 2 {
            return Ok(());
        }
        match self.write_checkpoint() {
            Err(e) if e.code == ErrorCode::HostCrashed => Err(self.handle_crash(e)),
            r => {
                if let Err(e) = r {
                    self.log
                        .line(&format!("checkpoint before a round failed: {e}"));
                }
                let _ = self.sync_manifest();
                Ok(())
            }
        }
    }

    fn run_checkpoint(&mut self, when: &str) {
        self.ckpt_pending = false;
        match self.write_checkpoint() {
            Ok(()) => {}
            Err(e) if e.code == ErrorCode::HostCrashed => {
                // Nobody is waiting for an answer: the next command gets it (`notice`).
                let e = self.handle_crash(e);
                self.log
                    .line(&format!("host died during the {when} checkpoint: {e}"));
            }
            Err(e) => {
                self.log.line(&format!("{when} checkpoint failed: {e}"));
                self.ckpt_pending = true;
                self.ckpt_failed = Some(Instant::now());
            }
        }
        let _ = self.sync_manifest();
    }

    fn idle_limit(&self) -> Duration {
        if self.has_doc || self.args.idle_timeout.is_zero() {
            self.args.idle_timeout
        } else {
            self.args.idle_timeout.min(IDLE_WITHOUT_DOC)
        }
    }

    /// How long the executor may sleep before it has something to do.
    pub fn next_wait(&self) -> Duration {
        let mut wait = POLL_CAP;
        let idle = self.last_activity.elapsed();
        if self.ckpt_pending && self.has_doc && self.ckpt_failed.is_none() {
            wait = wait.min(CHECKPOINT_IDLE.saturating_sub(idle));
        }
        let limit = self.idle_limit();
        if !limit.is_zero() {
            wait = wait.min(limit.saturating_sub(idle));
        }
        if let Some((_, quiet)) = self.picture_due() {
            wait = wait.min(quiet.saturating_sub(idle));
        }
        wait.max(Duration::from_millis(1))
    }

    /// The change to draw a picture of, and the quiet that takes.
    fn picture_due(&self) -> Option<(u64, Duration)> {
        if !self.has_doc || !self.history.feed.watched() {
            return None;
        }
        let quiet = self.history.quiet_needed(self.weight.document_bytes);
        self.history.due().map(|seq| (seq, quiet))
    }

    /// The longest side a picture of the document may have. GIMP never enlarges by itself.
    fn pixel_side(&mut self) -> u32 {
        if self.kind != Some(BackendKind::Inkscape) {
            return LONGEST_SIDE;
        }
        let info = self.backend.as_mut().and_then(|b| b.doc_info().ok());
        info.map_or(LONGEST_SIDE, |i| {
            let px = |k: &str, or: f64| i.extra[k].as_f64().unwrap_or(or);
            let side = px("width_px", i.width).max(px("height_px", i.height));
            (side.ceil() as u32).clamp(1, LONGEST_SIDE)
        })
    }

    /// Draw the present state for whoever watches.
    fn draw_picture(&mut self, seq: u64) {
        let short = self.tight_memory().is_some()
            || self
                .written_dirs()
                .iter()
                .any(|d| disk::require(self.env.memory.disk_headroom(), d).is_err());
        if short {
            return self.history.give_up(seq);
        }
        // All that a request may have to wait for counts.
        let started = Instant::now();
        // GIMP may die of it, as of a round.
        if self.checkpoint_if_worth_it().is_err() {
            return;
        }
        let max_size = self.pixel_side();
        let drawn = self
            .history
            .picture_path()
            .map_err(SumiError::from)
            .and_then(|path| {
                self.bk()?.preview(&PreviewRequest {
                    path,
                    max_size,
                    region: None,
                    page: None,
                    background: None,
                    apart: true,
                })
            });
        match drawn {
            Ok(p) => {
                let cost = (started.elapsed(), self.weight.document_bytes);
                self.history.drawn(seq, &p.path, (p.width, p.height), cost);
            }
            Err(e) => {
                self.history.give_up(seq);
                self.log.line(&format!("drawing a picture failed: {e}"));
                if e.code == ErrorCode::HostCrashed {
                    self.handle_crash(e);
                    let _ = self.sync_manifest();
                }
            }
        }
    }

    /// Tell observers what has happened since the last call, now that the answer is out.
    pub fn publish(&mut self, req: Option<&Request>, written: Option<&Arc<Written>>) {
        let kind = self.kind.filter(|_| self.has_doc);
        let side = match self.history.has_offer() {
            true => self.pixel_side(),
            false => 0,
        };
        self.history.publish(
            req.map(|r| r.cmd.as_str()),
            req.and_then(|r| r.client.as_ref()),
            req.and_then(|r| r.origin.as_ref()),
            written,
            side,
        );
        if !self.done {
            let path = self.doc_path.as_deref().filter(|_| kind.is_some());
            self.history.feed.name(kind, path);
        }
    }

    /// Timer work when no request arrived: idle checkpoint, then parking.
    pub fn on_idle(&mut self) {
        let idle = self.last_activity.elapsed();
        let failed = self
            .ckpt_failed
            .is_some_and(|t| t.elapsed() < CHECKPOINT_RETRY);
        if self.ckpt_pending && self.has_doc && idle >= CHECKPOINT_IDLE && !failed {
            self.run_checkpoint("idle");
        } else if let Some((seq, quiet)) = self.picture_due()
            && idle >= quiet
        {
            self.draw_picture(seq);
        }
        let limit = self.idle_limit();
        if !limit.is_zero() && idle >= limit {
            self.park("idle timeout");
        }
    }

    /// Checkpoint, record `parked` (or `stopped` without a document), stop the host, exit.
    pub fn park(&mut self, why: &str) {
        self.stopping.store(true, Ordering::SeqCst);
        self.log.line(&format!("parking: {why}"));
        let mut state = SessionState::Stopped;
        if self.has_doc {
            let fresh = self
                .checkpoint
                .as_ref()
                .is_some_and(|c| !self.ckpt_pending && c.path.is_file());
            let ok = fresh
                || match self.write_checkpoint() {
                    Ok(()) => true,
                    Err(e) => {
                        self.log
                            .line(&format!("checkpoint while parking failed: {e}"));
                        false
                    }
                };
            if ok {
                state = SessionState::Parked;
                self.keep_snapshots();
            }
        }
        let _ = self.write_manifest(state);
        self.shutdown_backend();
        self.remove_runtime_files();
        self.done = true;
    }

    /// session.close: stop the host, forget the document and its checkpoint.
    pub fn close(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.shutdown_backend();
        self.checkpoint = None;
        self.has_doc = false;
        self.unrestored = false;
        self.named.clear();
        self.notice = None;
        self.origin = None;
        // Only once nothing refers to them any more.
        if self.write_manifest(SessionState::Stopped).is_ok() {
            self.remove_checkpoint_files();
            self.remove_kept_snapshots();
        }
        self.remove_runtime_files();
        self.done = true;
    }

    fn shutdown_backend(&mut self) {
        if let Some(mut b) = self.backend.take()
            && let Err(e) = b.shutdown()
        {
            self.log.line(&format!("backend shutdown: {e}"));
        }
    }

    pub fn remove_runtime_files(&self) {
        let _ = std::fs::remove_file(self.rt.socket_path(&self.name));
        let _ = std::fs::remove_file(self.rt.pid_path(&self.name));
    }
}

fn recovery_info(from: &str, s: &Source, lost: u64) -> Value {
    let (round, _, _) = s.at();
    let (checkpoint, file) = match s {
        Source::Checkpoint(c) => (Some(&c.path), None),
        Source::Origin(Origin::File(f)) => (None, Some(&f.path)),
        Source::Origin(_) => (None, None),
    };
    let mut v =
        json!({"from": from, "checkpoint": checkpoint, "round": round, "lost_rounds": lost});
    if let Some(f) = file {
        v["file"] = json!(f);
    }
    v
}

/// Delete scratch files last written before `last_used_ms`, keeping script results from the last hour.
fn sweep_scratch(dir: &Path, last_used_ms: u64, now_ms: u64) {
    const RESULT_KEEP_MS: u64 = 60 * 60 * 1000;
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let Some(mtime) = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
        else {
            continue;
        };
        if mtime >= last_used_ms {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let is_result = name.starts_with("result-") && name.ends_with(".json");
        if is_result && now_ms.saturating_sub(mtime) < RESULT_KEEP_MS {
            continue;
        }
        let _ = std::fs::remove_file(&path);
    }
}

fn highest_preview_number(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
            (digits.len() >= 4)
                .then(|| digits.parse::<u64>().ok())
                .flatten()
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::sweep_scratch;
    use std::time::{Duration, UNIX_EPOCH};

    fn touch(path: &std::path::Path, mtime_ms: u64) {
        std::fs::write(path, b"x").unwrap();
        let t = UNIX_EPOCH + Duration::from_millis(mtime_ms);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn sweep_keeps_recent_work_and_recent_results() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path();
        touch(&p.join("stale.svg"), 1_000_000);
        touch(&p.join("live.svg"), 9_500_000);
        touch(&p.join("result-0001.json"), 1_000_000);
        touch(&p.join("result-0002.json"), 8_000_000);
        std::fs::create_dir(p.join("sub")).unwrap();
        sweep_scratch(p, 9_000_000, 10_000_000);
        assert!(!p.join("stale.svg").exists());
        assert!(p.join("live.svg").exists());
        assert!(!p.join("result-0001.json").exists());
        assert!(p.join("result-0002.json").exists());
        assert!(p.join("sub").is_dir());
    }
}

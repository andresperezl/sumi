//! What happened to a session's document (docs/watch.md): one line per committed change in
//! `<session>/history/changes.jsonl` and small pictures of some of them, for whoever watches or
//! looks back.

use crate::conn::Written;
use crate::util::{Log, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use sumi_core::memory::parse_size;
use sumi_core::{BackendKind, SumiError, SumiResult};
use sumi_protocol::ErrorCode;
use sumi_protocol::messages::Labels;

pub(crate) const LIMIT_ENV: &str = "SUMI_HISTORY_LIMIT";
const DEFAULT_LIMIT: u64 = 200 << 20;
pub(crate) const LONGEST_SIDE: u32 = 1024;
const KEEP_CHANGES: usize = 10_000;
/// Rewriting the file is put off until this many more have come.
const SLACK: usize = 1_000;
const MOST_OBSERVERS: usize = 8;
pub(crate) const FILE: &str = "changes.jsonl";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    New,
    Open,
    Round,
    Undo,
    Restore,
    Recovered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Change {
    pub seq: u64,
    pub doc: u64,
    pub kind: Kind,
    pub round: u64,
    pub cmd: Option<String>,
    pub client: Option<String>,
    pub origin: Option<Labels>,
    pub at_ms: u64,
    #[serde(serialize_with = "sumi_core::backend::whole")]
    pub width: f64,
    #[serde(serialize_with = "sumi_core::backend::whole")]
    pub height: f64,
    pub same_as: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost_rounds: Option<u64>,
}

impl Change {
    /// The first change that left this very state.
    fn state(&self) -> u64 {
        self.same_as.unwrap_or(self.seq)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Frame {
    pub seq: u64,
    pub file: String,
    pub width: u32,
    pub height: u32,
}

/// One line of the file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Entry {
    Change {
        /// [`sumi_core::runtime::SessionManifest::rev`] of the state.
        rev: u64,
        #[serde(flatten)]
        change: Arc<Change>,
    },
    Frame(Frame),
    /// Where to go on counting after older lines were deleted.
    Base {
        seq: u64,
        doc: u64,
    },
}

/// The file's content.
#[derive(Debug, Default)]
pub(crate) struct Story {
    pub changes: VecDeque<(u64, Arc<Change>)>,
    pub frames: BTreeMap<u64, Frame>,
    pub seq: u64,
    doc: u64,
}

impl Story {
    pub fn read(dir: &Path) -> Story {
        let mut s = Story::default();
        let text = std::fs::read(dir.join(FILE)).unwrap_or_default();
        // A line a killed daemon did not finish says nothing.
        for line in text.split(|b| *b == b'\n') {
            if let Ok(e) = serde_json::from_slice(line) {
                s.take(e);
            }
        }
        s
    }

    fn take(&mut self, e: Entry) {
        match e {
            Entry::Change { rev, change } => {
                (self.seq, self.doc) = (change.seq, change.doc);
                self.changes.push_back((rev, change));
            }
            Entry::Frame(f) => {
                self.frames.insert(f.seq, f);
            }
            Entry::Base { seq, doc } => (self.seq, self.doc) = (seq, doc),
        }
    }

    pub fn last(&self) -> Option<&Arc<Change>> {
        self.changes.back().map(|(_, c)| c)
    }

    /// The changes after `seq`, oldest first.
    pub fn after(&self, seq: u64) -> impl Iterator<Item = &Arc<Change>> {
        let from = self.changes.partition_point(|(_, c)| c.seq <= seq);
        self.changes.range(from..).map(|(_, c)| c)
    }
}

pub(crate) fn change_line(session: &str, c: &Change) -> Value {
    line(session, "change", json!(c))
}

pub(crate) fn frame_line(session: &str, dir: &Path, f: &Frame) -> Value {
    let mut v = json!({"seq": f.seq});
    if let (Some(v), Some(p)) = (v.as_object_mut(), picture(dir, f).as_object_mut()) {
        v.append(p);
    }
    line(session, "frame", v)
}

fn picture(dir: &Path, f: &Frame) -> Value {
    json!({"path": dir.join(&f.file), "width": f.width, "height": f.height})
}

pub(crate) fn session_line(
    session: &str,
    state: &str,
    backend: Option<BackendKind>,
    name: Option<&str>,
    dir: &Path,
    story: &Story,
) -> Value {
    let last = story.last();
    // What a viewer shows of a session before anything else happens in it.
    let there = |f: &&Frame| dir.join(&f.file).is_file();
    let frame = story.frames.values().rev().find(there).map(|f| {
        let mut v = picture(dir, f);
        v["seq"] = json!(f.seq);
        v
    });
    let origin = story
        .changes
        .iter()
        .rev()
        .find_map(|(_, c)| c.origin.as_ref());
    line(
        session,
        "session",
        json!({
            "state": state, "backend": backend, "name": name,
            "seq": last.map_or(0, |c| c.seq), "at_ms": last.map(|c| c.at_ms),
            "frame": frame, "origin": origin,
        }),
    )
}

fn line(session: &str, kind: &str, mut fields: Value) -> Value {
    let mut v = json!({"watch": 1, "session": session, "type": kind});
    if let (Some(v), Some(f)) = (v.as_object_mut(), fields.as_object_mut()) {
        v.append(f);
    }
    v
}

/// The answer of session.history.
pub(crate) fn look_back(
    dir: &Path,
    limit: usize,
    before: Option<u64>,
    after: Option<u64>,
) -> Value {
    let story = Story::read(dir);
    let dropped = story.changes.len().saturating_sub(KEEP_CHANGES);
    let asked: Vec<&Arc<Change>> = story
        .changes
        .iter()
        .skip(dropped)
        .map(|(_, c)| c)
        .filter(|c| after.is_none_or(|a| c.seq > a) && before.is_none_or(|b| c.seq < b))
        .collect();
    let left_out = asked.len().saturating_sub(limit);
    let changes: Vec<Value> = asked[left_out..]
        .iter()
        .map(|c| {
            let mut v = json!(c);
            v["frame"] = story
                .frames
                .get(&c.seq)
                .filter(|f| dir.join(&f.file).is_file())
                .map_or(Value::Null, |f| picture(dir, f));
            v
        })
        .collect();
    json!({"seq": story.seq, "changes": changes, "more": left_out > 0})
}

/// Delete a history but for the numbers, which are never used twice.
pub(crate) fn expire(dir: &Path) -> std::io::Result<()> {
    let story = Story::read(dir);
    if story.changes.is_empty() {
        return Ok(());
    }
    rewrite(
        dir,
        [Entry::Base {
            seq: story.seq,
            doc: story.doc,
        }],
    )?;
    for e in std::fs::read_dir(dir)?.flatten() {
        if e.file_name() != FILE {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

fn rewrite(dir: &Path, entries: impl IntoIterator<Item = Entry>) -> std::io::Result<()> {
    let mut text = Vec::new();
    for e in entries {
        serde_json::to_writer(&mut text, &e)?;
        text.push(b'\n');
    }
    let tmp = dir.join("changes.tmp");
    std::fs::write(&tmp, text)?;
    sumi_core::sys::replace(tmp, dir.join(FILE))
}

// ---- what executor, observers and the picture worker share

/// What observers are told, in order.
#[derive(Clone)]
enum Event {
    /// To be told once the answer to its request has been written.
    Change(Arc<Change>, Option<Arc<Written>>),
    Frame(Frame),
    /// The document's backend and file name changed.
    Named(Value),
}

struct Shared {
    story: Story,
    events: VecDeque<Event>,
    /// Number of `events[0]`.
    first: u64,
    file: Option<File>,
    /// Bytes of pictures on disk.
    bytes: u64,
    named: (Option<BackendKind>, Option<String>),
    failed: bool,
}

pub(crate) struct Feed {
    session: String,
    dir: PathBuf,
    limit: Option<u64>,
    log: Log,
    shared: Mutex<Shared>,
    news: Condvar,
    observers: AtomicUsize,
}

pub(crate) fn picture_file(seq: u64) -> String {
    format!("{seq:06}.png")
}

impl Feed {
    /// Only the holder of the session's lock may do this.
    pub fn open(session: &str, dir: PathBuf, log: Log) -> Feed {
        let limit = match std::env::var(LIMIT_ENV) {
            Ok(v) if !v.is_empty() => parse_size(&v).unwrap_or_else(|e| {
                log.line(&format!("{LIMIT_ENV}: {e}; the default is used"));
                Some(DEFAULT_LIMIT)
            }),
            _ => Some(DEFAULT_LIMIT),
        };
        let mut story = Story::read(&dir);
        let mut bytes = 0;
        let mut there = BTreeSet::new();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name == FILE {
                continue;
            }
            if name.starts_with('.') || !name.ends_with(".png") {
                let _ = std::fs::remove_file(e.path());
                continue;
            }
            bytes += e.metadata().map_or(0, |m| m.len());
            there.insert(name);
        }
        story.frames.retain(|_, f| there.contains(&f.file));
        Feed {
            session: session.to_string(),
            dir,
            limit,
            log,
            shared: Mutex::new(Shared {
                story,
                events: VecDeque::new(),
                first: 0,
                file: None,
                bytes,
                named: (None, None),
                failed: false,
            }),
            news: Condvar::new(),
            observers: AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn watched(&self) -> bool {
        self.observers.load(Ordering::SeqCst) > 0
    }

    fn write(&self, s: &mut Shared, entries: &[Entry]) {
        let mut text = Vec::new();
        for e in entries {
            if serde_json::to_writer(&mut text, e).is_ok() {
                text.push(b'\n');
            }
        }
        let r = match &mut s.file {
            Some(f) => f.write_all(&text),
            None => self.append_to().and_then(|mut f| {
                let r = f.write_all(&text);
                s.file = Some(f);
                r
            }),
        };
        // Watching goes on without it.
        if let Err(e) = &r
            && !s.failed
        {
            self.log.line(&format!("writing the history: {e}"));
        }
        s.failed = r.is_err();
        if s.failed {
            s.file = None;
        }
    }

    fn append_to(&self) -> std::io::Result<File> {
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(FILE);
        let torn = std::fs::read(&path).is_ok_and(|t| t.last().is_some_and(|b| *b != b'\n'));
        let mut f = OpenOptions::new().create(true).append(true).open(path)?;
        if torn {
            f.write_all(b"\n")?;
        }
        Ok(f)
    }

    fn tell(&self, s: &mut Shared, e: Event) {
        s.events.push_back(e);
        while s.events.len() > KEEP_CHANGES {
            s.events.pop_front();
            s.first += 1;
        }
        self.news.notify_all();
    }

    fn add_changes(&self, new: Vec<(u64, Change)>, written: Option<&Arc<Written>>) {
        let mut s = self.lock();
        let mut entries = Vec::new();
        for (rev, c) in new {
            let change = Arc::new(c);
            s.story.take(Entry::Change {
                rev,
                change: change.clone(),
            });
            entries.push(Entry::Change {
                rev,
                change: change.clone(),
            });
            // A state that is back has its picture already.
            let old = change.same_as.and_then(|a| s.story.frames.get(&a).cloned());
            self.tell(&mut s, Event::Change(change.clone(), written.cloned()));
            if let Some(f) = old {
                let f = Frame {
                    seq: change.seq,
                    ..f
                };
                s.story.take(Entry::Frame(f.clone()));
                entries.push(Entry::Frame(f.clone()));
                self.tell(&mut s, Event::Frame(f));
            }
        }
        self.write(&mut s, &entries);
        if s.story.changes.len() >= KEEP_CHANGES + SLACK {
            self.forget_oldest(&mut s);
        }
    }

    /// A finished picture takes its place.
    fn add_frame(&self, seq: u64, from: &Path, width: u32, height: u32) -> std::io::Result<()> {
        let file = picture_file(seq);
        let bytes = from.metadata()?.len();
        sumi_core::sys::replace(from, self.dir.join(&file))?;
        let f = Frame {
            seq,
            file,
            width,
            height,
        };
        let mut s = self.lock();
        s.bytes += bytes;
        s.story.take(Entry::Frame(f.clone()));
        self.write(&mut s, &[Entry::Frame(f.clone())]);
        self.tell(&mut s, Event::Frame(f));
        self.thin(&mut s);
        Ok(())
    }

    /// Over the limit, pictures of the older half go, those closest to their neighbours first: the
    /// beginning of a design stays visible, only more coarsely.
    fn thin(&self, s: &mut Shared) {
        let Some(limit) = self.limit.filter(|l| s.bytes > *l) else {
            return;
        };
        let mut first = BTreeMap::new();
        for (seq, f) in &s.story.frames {
            first.entry(f.file.clone()).or_insert(*seq);
        }
        let mut left: Vec<(u64, String)> = first.into_iter().map(|(f, seq)| (seq, f)).collect();
        left.sort();
        while s.bytes > limit / 10 * 9 && left.len() > 2 {
            let older = 1..(left.len() / 2).max(2);
            let Some(i) = older.min_by_key(|i| left[i + 1].0 - left[i - 1].0) else {
                return;
            };
            self.remove(s, &BTreeSet::from([left.remove(i).1]));
        }
    }

    fn remove(&self, s: &mut Shared, gone: &BTreeSet<String>) {
        for f in gone {
            let p = self.dir.join(f);
            s.bytes = s.bytes.saturating_sub(p.metadata().map_or(0, |m| m.len()));
            let _ = std::fs::remove_file(p);
        }
        s.story.frames.retain(|_, f| !gone.contains(&f.file));
    }

    fn forget_oldest(&self, s: &mut Shared) {
        let n = s.story.changes.len() - KEEP_CHANGES;
        s.story.changes.drain(..n);
        let oldest = s.story.changes.front().map_or(0, |(_, c)| c.seq);
        let kept = s.story.frames.split_off(&oldest);
        let old = std::mem::replace(&mut s.story.frames, kept);
        let used: BTreeSet<&String> = s.story.frames.values().map(|f| &f.file).collect();
        let gone = old
            .into_values()
            .map(|f| f.file)
            .filter(|f| !used.contains(f))
            .collect();
        self.remove(s, &gone);
        let mut all = Vec::new();
        for (rev, change) in &s.story.changes {
            all.push(Entry::Change {
                rev: *rev,
                change: change.clone(),
            });
            all.extend(s.story.frames.get(&change.seq).cloned().map(Entry::Frame));
        }
        if let Err(e) = rewrite(&self.dir, all) {
            self.log.line(&format!("shortening the history: {e}"));
        }
        s.file = None;
    }

    /// The document as its viewers know it: which program has it, and the file's name.
    pub fn name(&self, backend: Option<BackendKind>, path: Option<&Path>) {
        let name = path
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        let mut s = self.lock();
        if s.named != (backend, name.clone()) {
            s.named = (backend, name);
            let v = self.state(&s);
            self.tell(&mut s, Event::Named(v));
        }
    }

    fn state(&self, s: &Shared) -> Value {
        let (backend, name) = &s.named;
        session_line(
            &self.session,
            "running",
            *backend,
            name.as_deref(),
            &self.dir,
            &s.story,
        )
    }

    /// Serve one observer that has seen everything up to `after`, on its connection's thread.
    /// `send` gets None when there was nothing to say for `pause`; it returns false once nobody
    /// listens.
    pub fn observe(
        &self,
        after: u64,
        pause: Duration,
        stopping: &dyn Fn() -> bool,
        send: &mut dyn FnMut(Option<Value>) -> bool,
    ) -> SumiResult<()> {
        let _place = Place::take(&self.observers)?;
        let (mut lines, mut at) = {
            let s = self.lock();
            let mut lines = vec![self.state(&s)];
            // An observer that comes back may have missed the picture of the last one it saw.
            for f in s.story.frames.range(after..=after).map(|(_, f)| f) {
                lines.push(frame_line(&self.session, &self.dir, f));
            }
            for c in s.story.after(after) {
                lines.push(change_line(&self.session, c));
                if let Some(f) = s.story.frames.get(&c.seq) {
                    lines.push(frame_line(&self.session, &self.dir, f));
                }
            }
            (lines, s.first + s.events.len() as u64)
        };
        loop {
            for v in lines.drain(..) {
                if !send(Some(v)) {
                    return Ok(());
                }
            }
            let news: Vec<Event> = {
                let s = self.lock();
                let (s, _) = self
                    .news
                    .wait_timeout_while(s, pause, |s| {
                        s.first + s.events.len() as u64 <= at && !stopping()
                    })
                    .unwrap_or_else(PoisonError::into_inner);
                let from = at.saturating_sub(s.first) as usize;
                at = s.first + s.events.len() as u64;
                s.events
                    .range(from.min(s.events.len())..)
                    .cloned()
                    .collect()
            };
            if news.is_empty() && (stopping() || !send(None)) {
                return Ok(());
            }
            for e in news {
                lines.push(match e {
                    Event::Change(c, written) => {
                        if let Some(w) = written {
                            w.wait(Duration::from_secs(2));
                        }
                        change_line(&self.session, &c)
                    }
                    Event::Frame(f) => frame_line(&self.session, &self.dir, &f),
                    Event::Named(v) => v,
                });
            }
        }
    }

    /// The daemon ends: let observers go.
    pub fn wake(&self) {
        drop(self.lock());
        self.news.notify_all();
    }
}

struct Place<'a>(&'a AtomicUsize);

impl<'a> Place<'a> {
    fn take(n: &'a AtomicUsize) -> SumiResult<Self> {
        if n.fetch_add(1, Ordering::SeqCst) >= MOST_OBSERVERS {
            n.fetch_sub(1, Ordering::SeqCst);
            return Err(SumiError::new(
                ErrorCode::ResourceLimit,
                format!("{MOST_OBSERVERS} observers already watch this session"),
            )
            .with_hint("Stop one that is no longer needed."));
        }
        Ok(Place(n))
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

// ---- the executor's side

/// A picture the agent had drawn, to be made small enough.
struct Large {
    seq: u64,
    file: PathBuf,
    side: u32,
}

/// What the executor notes while it works, and publishes once the answer is out.
pub(crate) struct History {
    pub feed: Arc<Feed>,
    pending: Vec<(u64, Change)>,
    /// The change that first left the present state.
    pub state: Option<u64>,
    /// The same for each state of the document that may come back.
    states: BTreeMap<u64, u64>,
    /// A picture of the present state the agent asked for.
    offered: Option<(PathBuf, u32, u32)>,
    /// Its picture is made, being made, or cannot be.
    settled: u64,
    /// How long the last picture took, and of how large a document it was.
    cost: Option<(Duration, u64)>,
    /// What the agent's rounds take, the latest counting most.
    usual_round: Option<Duration>,
    worker: Option<SyncSender<Large>>,
    next_tmp: u64,
}

impl History {
    pub fn new(feed: Arc<Feed>) -> Self {
        let mut states = BTreeMap::new();
        let mut state = None;
        {
            let s = feed.lock();
            for (rev, c) in &s.story.changes {
                // States after one that was gone back to are gone, and their numbers used again.
                states.split_off(rev);
                states.insert(*rev, c.state());
                state = Some(c.state());
            }
        }
        Self {
            feed,
            pending: Vec::new(),
            state,
            states,
            offered: None,
            settled: 0,
            cost: None,
            usual_round: None,
            worker: None,
            next_tmp: 0,
        }
    }

    /// (rev, seq, doc) of the latest change.
    fn latest(&self) -> (Option<u64>, u64, u64) {
        if let Some((rev, c)) = self.pending.last() {
            return (Some(*rev), c.seq, c.doc);
        }
        let s = self.feed.lock();
        let rev = s.story.changes.back().map(|(r, _)| *r);
        (rev, s.story.seq, s.story.doc)
    }

    fn note(&mut self, kind: Kind, rev: u64, round: u64, size: (f64, f64), same_as: Option<u64>) {
        let (_, seq, doc) = self.latest();
        let change = Change {
            seq: seq + 1,
            doc: if kind == Kind::New {
                doc + 1
            } else {
                doc.max(1)
            },
            kind,
            round,
            cmd: None,
            client: None,
            origin: None,
            at_ms: now_ms(),
            width: size.0,
            height: size.1,
            same_as,
            lost_rounds: None,
        };
        self.state = Some(change.state());
        self.states.split_off(&rev);
        self.states.insert(rev, change.state());
        self.pending.push((rev, change));
        self.withdraw_offer();
    }

    /// Another document took the place of the one before.
    pub fn document(&mut self, rev: u64, size: (f64, f64)) {
        (self.cost, self.usual_round) = (None, None);
        self.note(Kind::New, rev, 0, size, None);
    }

    pub fn round(&mut self, rev: u64, round: u64, size: (f64, f64)) {
        self.note(Kind::Round, rev, round, size, None);
    }

    pub fn undo(&mut self, rev: u64, round: u64, size: (f64, f64), to: Option<u64>) {
        self.note(Kind::Undo, rev, round, size, to);
    }

    /// The round just noted was the restoring of a named snapshot.
    pub fn was_restore(&mut self, of: Option<u64>) {
        if let Some((rev, c)) = self.pending.last_mut() {
            (c.kind, c.same_as) = (Kind::Restore, of);
            self.state = Some(c.state());
            self.states.insert(*rev, c.state());
        }
    }

    /// The state `rev` was brought back; `reached` is the one the session had got to.
    pub fn recovered(&mut self, rev: u64, reached: u64, round: u64, size: (f64, f64)) {
        // Nobody has heard of what this request did after it.
        self.pending.retain(|(r, _)| *r <= rev);
        let (was, _, _) = self.latest();
        self.states.split_off(&(rev + 1));
        self.withdraw_offer();
        if was == Some(rev) {
            self.state = self.states.get(&rev).copied();
            return;
        }
        let same_as = self.states.get(&rev).copied();
        self.note(Kind::Recovered, rev, round, size, same_as);
        if let Some((_, c)) = self.pending.last_mut() {
            let reached = reached.max(was.unwrap_or(0));
            c.lost_rounds = Some(reached.saturating_sub(rev));
        }
    }

    fn tmp(&mut self) -> PathBuf {
        self.next_tmp += 1;
        self.feed.dir.join(format!(".{}.png", self.next_tmp))
    }

    /// `file` shows the whole document as it is now.
    pub fn offer(&mut self, file: &Path, width: u32, height: u32) {
        let link = self.tmp();
        let _ = std::fs::create_dir_all(&self.feed.dir);
        let kept = std::fs::hard_link(file, &link)
            .or_else(|_| std::fs::copy(file, &link).map(|_| ()))
            .is_ok();
        self.withdraw_offer();
        self.offered = kept.then_some((link, width, height));
    }

    pub fn has_offer(&self) -> bool {
        self.offered.is_some()
    }

    pub fn withdraw_offer(&mut self) {
        if let Some((f, ..)) = self.offered.take() {
            let _ = std::fs::remove_file(f);
        }
    }

    /// Record what happened since the last call. `written` is the answer to the request that did it.
    pub fn publish(
        &mut self,
        cmd: Option<&str>,
        client: Option<&String>,
        origin: Option<&Labels>,
        written: Option<&Arc<Written>>,
        side: u32,
    ) {
        if !self.pending.is_empty() {
            let mut new = std::mem::take(&mut self.pending);
            for (_, c) in new.iter_mut().filter(|(_, c)| c.kind != Kind::Recovered) {
                if c.kind == Kind::New && cmd == Some("session.open") {
                    c.kind = Kind::Open;
                }
                c.cmd = cmd.map(str::to_string);
                c.client = client.cloned();
                c.origin = origin.cloned();
            }
            self.feed.add_changes(new, written);
        }
        let Some((file, w, h)) = self.offered.take() else {
            return;
        };
        let seq = self.due();
        match seq {
            Some(seq) if w.max(h) <= side => {
                if self.feed.add_frame(seq, &file, w, h).is_ok() {
                    self.settled = seq;
                    return;
                }
            }
            Some(seq) => {
                self.settled = seq;
                let feed = self.feed.clone();
                let worker = self.worker.get_or_insert_with(|| shrinker(feed));
                if worker
                    .try_send(Large {
                        seq,
                        file: file.clone(),
                        side,
                    })
                    .is_ok()
                {
                    return;
                }
                self.settled = 0;
            }
            None => {}
        }
        let _ = std::fs::remove_file(file);
    }

    /// The latest change, if it still lacks a picture.
    pub fn due(&self) -> Option<u64> {
        let s = self.feed.lock();
        let seq = s.story.last()?.seq;
        (seq != self.settled && !s.story.frames.contains_key(&seq)).then_some(seq)
    }

    /// How long the session has to be quiet before a picture is drawn: an agent that comes back
    /// meets one rarely enough not to notice. One that takes long beside the agent's own rounds
    /// would be noticed sooner.
    pub fn quiet_needed(&self, document_bytes: u64) -> Duration {
        const LEAST: Duration = Duration::from_secs(1);
        let Some((took, bytes)) = self.cost else {
            return LEAST * 2;
        };
        let grown = document_bytes as f64 / bytes.max(1) as f64;
        let took = took.mul_f64(grown.clamp(1.0, 100.0));
        let beside = match self.usual_round {
            Some(r) => took.as_secs_f64() / r.as_secs_f64().max(0.001) / 1.5,
            None => 1.0,
        };
        (took * 20).mul_f64(beside.clamp(1.0, 10.0)).max(LEAST)
    }

    /// Whether the running request has changed the document.
    pub fn changed(&self) -> bool {
        !self.pending.is_empty()
    }

    /// A request that did took this long.
    pub fn worked(&mut self, took: Duration) {
        self.usual_round = Some(match self.usual_round {
            Some(u) => u.mul_f64(0.8) + took.mul_f64(0.2),
            None => took,
        });
    }

    pub fn picture_path(&mut self) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&self.feed.dir)?;
        Ok(self.tmp())
    }

    pub fn drawn(&mut self, seq: u64, file: &Path, size: (u32, u32), cost: (Duration, u64)) {
        self.cost = Some(cost);
        self.settled = seq;
        if let Err(e) = self.feed.add_frame(seq, file, size.0, size.1) {
            self.feed.log.line(&format!("keeping a picture: {e}"));
        }
    }

    /// Not again before the next change.
    pub fn give_up(&mut self, seq: u64) {
        self.settled = seq;
    }
}

/// Makes the agent's larger previews small, apart from the executor.
fn shrinker(feed: Arc<Feed>) -> SyncSender<Large> {
    let (tx, rx) = sync_channel::<Large>(4);
    std::thread::spawn(move || {
        for l in rx {
            let small = l.file.with_extension("small.png");
            let r = sumi_imaging::downscale_png(&l.file, &small, l.side)
                .and_then(|(w, h)| Ok(feed.add_frame(l.seq, &small, w, h)?));
            if let Err(e) = r {
                feed.log.line(&format!("shrinking a preview: {e}"));
                let _ = std::fs::remove_file(&small);
            }
            let _ = std::fs::remove_file(&l.file);
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(dir: &Path, limit: Option<u64>) -> Feed {
        let mut f = Feed::open("t", dir.join("history"), Log::new(dir.join("log")));
        f.limit = limit;
        f
    }

    fn change(seq: u64) -> (u64, Change) {
        let c = json!({"seq": seq, "doc": 1, "kind": "round", "round": seq, "cmd": null, "client": null,
            "origin": null, "at_ms": 0, "width": 1, "height": 1, "same_as": null});
        (seq, serde_json::from_value(c).unwrap())
    }

    fn picture(f: &Feed, seq: u64) {
        let tmp = f.dir.join(".p.png");
        std::fs::write(&tmp, [0; 1000]).unwrap();
        f.add_frame(seq, &tmp, 1, 1).unwrap();
    }

    #[test]
    fn the_beginning_stays_visible_when_pictures_are_thinned() {
        let dir = tempfile::tempdir().unwrap();
        let f = feed(dir.path(), Some(20_000));
        for n in 1..=100 {
            f.add_changes(vec![change(n)], None);
            picture(&f, n);
        }
        let kept: Vec<u64> = f.lock().story.frames.keys().copied().collect();
        assert!(kept.len() <= 20 && kept.len() >= 17, "{kept:?}");
        assert_eq!((kept[0], *kept.last().unwrap()), (1, 100));
        assert!(kept.windows(2).all(|w| w[1] - w[0] < 25), "{kept:?}");
        let again = feed(dir.path(), None);
        assert_eq!(again.lock().story.frames.len(), kept.len());
        assert_eq!(again.lock().bytes, kept.len() as u64 * 1000);
    }

    #[test]
    fn the_oldest_changes_go_and_the_file_with_them() {
        let dir = tempfile::tempdir().unwrap();
        let f = feed(dir.path(), None);
        f.add_changes((1..=5).map(change).collect(), None);
        picture(&f, 5);
        f.add_changes((6..=11_000).map(change).collect(), None);
        let s = Story::read(&f.dir);
        assert_eq!(
            (s.changes.len(), s.changes[0].1.seq, s.seq),
            (KEEP_CHANGES, 1001, 11_000)
        );
        assert!(!f.dir.join(picture_file(5)).exists());
        f.add_changes(vec![change(11_001)], None);
        assert_eq!(Story::read(&f.dir).seq, 11_001);
    }

    #[test]
    fn slow_pictures_beside_quick_rounds_wait_longer() {
        let dir = tempfile::tempdir().unwrap();
        let mut h = History::new(Arc::new(feed(dir.path(), None)));
        let ms = Duration::from_millis;
        assert_eq!(h.quiet_needed(1), ms(2000));
        h.cost = Some((ms(20), 1));
        assert_eq!(h.quiet_needed(1), ms(1000));
        h.cost = Some((ms(900), 1));
        assert_eq!(h.quiet_needed(1), ms(18_000));
        h.worked(ms(300));
        assert_eq!(h.quiet_needed(1), ms(36_000));
        h.worked(ms(30_000));
        assert_eq!(h.quiet_needed(1), ms(18_000));
    }

    #[test]
    fn a_line_cut_short_by_a_kill_costs_only_itself() {
        let dir = tempfile::tempdir().unwrap();
        let f = feed(dir.path(), None);
        f.add_changes(vec![change(1)], None);
        let path = f.dir.join(FILE);
        let mut text = std::fs::read(&path).unwrap();
        text.extend(b"{\"type\":\"change\",\"rev\":2,\"se");
        std::fs::write(&path, text).unwrap();
        let f = feed(dir.path(), None);
        assert_eq!(f.lock().story.seq, 1);
        f.add_changes(vec![change(2)], None);
        assert_eq!(Story::read(&f.dir).changes.len(), 2);
    }
}

//! `run_daemon`: lock, socket, accept thread, and the executor loop that owns the session.

use crate::DaemonArgs;
use crate::conn::{ConnCtx, Job, accept_loop};
use crate::history::Feed;
use crate::session::Session;
use crate::util::{Log, open_lock_file, sweep_dead_sessions, try_lock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sumi_core::runtime::validate_session_name;
use sumi_core::sys::{self, UnixListener};
use sumi_core::*;
use sumi_protocol::Response;

pub(crate) fn run(args: DaemonArgs, factory: Arc<dyn BackendFactory>) -> SumiResult<()> {
    if !sys::ported() {
        return Err(SumiError::host_unavailable(
            "sumi does not run on this system yet",
        ));
    }
    validate_session_name(&args.session)?;
    let rt = args.runtime.clone();
    let name = args.session.clone();
    let dir = rt.session_dir(&name);
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(rt.previews_dir(&name))?;
    std::fs::create_dir_all(rt.scratch_dir(&name))?;

    let lock = open_lock_file(&rt.lock_path(&name))?;
    // Others take it for a moment to see whether we are alive.
    let until = Instant::now() + Duration::from_millis(500);
    while !try_lock(&lock)? {
        if Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        return Err(SumiError::invalid_state(format!(
            "session '{name}' already has a running daemon"
        ))
        .with_hint("Talk to the running daemon, or `sumi --session NAME session.close` first."));
    }
    let log = Log::new(rt.log_path(&name));
    log.line(&format!("daemon starting (pid {})", std::process::id()));
    sys::catch_terminate();

    // Only the lock holder may touch these files: anything already there is stale.
    let sock_path = rt.socket_path(&name);
    let _ = std::fs::remove_file(&sock_path);
    let addr = sumi_core::runtime::socket_address(&sock_path)?;
    let listener = UnixListener::bind(&addr)
        .map_err(|e| SumiError::io(format!("binding {}: {e}", addr.display())))?;
    std::fs::write(rt.pid_path(&name), format!("{}\n", std::process::id()))?;

    let stopping = Arc::new(AtomicBool::new(false));
    let feed = Arc::new(Feed::open(&name, rt.history_dir(&name), log.clone()));
    let (tx, rx) = channel::<Job>();
    let ctx = Arc::new(ConnCtx {
        tx,
        stopping: stopping.clone(),
        busy: AtomicU64::new(0),
        conns: Mutex::new(Default::default()),
        next_conn: AtomicU64::new(0),
        log: log.clone(),
        feed: feed.clone(),
    });
    let acceptor = {
        let ctx = ctx.clone();
        std::thread::spawn(move || accept_loop(listener, ctx))
    };

    {
        let rt = rt.clone();
        std::thread::spawn(move || sweep_dead_sessions(&rt));
    }
    let mut session = Session::new(args, factory, stopping.clone(), log.clone(), feed.clone());
    session.init_from_manifest();
    session.publish(None, None);
    serve(&mut session, &rx);

    // Leave nothing behind that a later daemon could mistake for its own, and only then
    // release the lock.
    session.remove_runtime_files();
    stopping.store(true, Ordering::SeqCst);
    feed.wake();
    drain(&rx);
    drop(rx);
    ctx.shutdown_all();
    let _ = acceptor.join();
    if addr != sock_path
        && let Some(alias) = addr.parent()
    {
        // The short alias symlink exists only for this session's long path.
        let _ = std::fs::remove_file(alias);
    }
    log.line("daemon stopped");
    drop(lock);
    Ok(())
}

fn serve(session: &mut Session, rx: &Receiver<Job>) {
    while !session.done {
        if sys::terminate_requested() {
            session.park("SIGTERM");
            break;
        }
        match rx.recv_timeout(session.next_wait()) {
            Ok(job) => {
                // A ping is a liveness probe (session.list sends one), not use of the session.
                let activity = job.req.cmd != "session.ping";
                run_job(session, job);
                if activity {
                    session.checkpoint_if_busy();
                    session.last_activity = Instant::now();
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                session.on_idle();
                session.publish(None, None);
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn run_job(session: &mut Session, job: Job) {
    let started = Instant::now();
    let id = job.req.id.clone();
    let result = session.handle(&job.req);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let resp = match result {
        Ok(v) => Response::success(id, v, ms),
        Err(e) => Response::failure(id, e, ms),
    };
    let _ = job.reply.send(resp);
    if session.history.changed() {
        session.history.worked(started.elapsed());
    }
    session.publish(Some(&job.req), Some(&job.written));
    if std::mem::take(&mut session.telling) {
        if job.written.wait(Duration::from_secs(2)) {
            session.notice_told();
            session.told_caller();
        }
    } else if session.done {
        // The client is owed its answer before the process goes away.
        job.written.wait(Duration::from_secs(2));
    }
}

/// Answer requests still queued when the daemon stops.
fn drain(rx: &Receiver<Job>) {
    while let Ok(job) = rx.try_recv() {
        let err = SumiError::new(
            ErrorCode::SessionStopping,
            "the session daemon is shutting down",
        )
        .with_detail("executed", serde_json::json!(false))
        .retryable(true);
        let _ = job
            .reply
            .send(Response::failure(job.req.id.clone(), err, 0.0));
        job.written.wait(Duration::from_millis(200));
    }
}

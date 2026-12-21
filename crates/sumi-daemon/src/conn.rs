//! Socket side of the daemon: the accept loop and one thread per connection. Connection threads
//! never touch the session; they forward requests to the executor and write keepalives until
//! the response is ready.

use crate::history::Feed;
use crate::util::{Log, poll_readable};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::messages::KEEPALIVE_INTERVAL;
use sumi_protocol::{ErrorCode, Frame, PROTOCOL_VERSION, Request, Response, SumiError};

/// Whether the response has been written to the client, or could not be.
#[derive(Default)]
pub(crate) struct Written {
    done: Mutex<Option<bool>>,
    cv: Condvar,
}

impl Written {
    pub fn set(&self, ok: bool) {
        *self.done.lock().unwrap() = Some(ok);
        self.cv.notify_all();
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        let guard = self.done.lock().unwrap();
        self.cv
            .wait_timeout_while(guard, timeout, |d| d.is_none())
            .is_ok_and(|(d, _)| *d == Some(true))
    }
}

pub(crate) struct Job {
    pub req: Request,
    pub reply: Sender<Response>,
    pub written: Arc<Written>,
}

pub(crate) struct ConnCtx {
    pub tx: Sender<Job>,
    pub stopping: Arc<AtomicBool>,
    /// Requests currently queued or running (for the shutdown grace period).
    pub busy: AtomicU64,
    pub conns: Mutex<HashMap<u64, UnixStream>>,
    pub next_conn: AtomicU64,
    pub log: Log,
    pub feed: Arc<Feed>,
}

impl ConnCtx {
    /// Close every connection (after a short grace period for in-flight replies).
    pub fn shutdown_all(&self) {
        let deadline = std::time::Instant::now() + Duration::from_millis(1000);
        while self.busy.load(Ordering::SeqCst) > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        for (_, s) in self.conns.lock().unwrap().drain() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

pub(crate) fn accept_loop(listener: UnixListener, ctx: Arc<ConnCtx>) {
    let _ = listener.set_nonblocking(true);
    let fd = listener.as_raw_fd();
    while !ctx.stopping.load(Ordering::SeqCst) {
        if !poll_readable(fd, 50) {
            continue;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nonblocking(false);
                let ctx = ctx.clone();
                std::thread::spawn(move || serve_connection(stream, ctx));
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => {
                ctx.log.line(&format!("accept failed: {e}"));
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn stopping_error() -> SumiError {
    SumiError::new(
        ErrorCode::SessionStopping,
        "the session daemon is shutting down",
    )
    .retryable(true)
}

fn parse_request(v: Value) -> Result<Request, Box<Response>> {
    let id = v.get("id").and_then(Value::as_str).map(String::from);
    if !v.is_object() {
        return Err(Box::new(Response::failure(
            None,
            SumiError::parse("request must be a JSON object"),
            0.0,
        )));
    }
    if v.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL_VERSION as u64) {
        let got = v.get("protocol").cloned().unwrap_or(Value::Null);
        return Err(Box::new(Response::failure(
            id,
            SumiError::new(
                ErrorCode::ProtocolMismatch,
                format!("this daemon speaks protocol {PROTOCOL_VERSION}, the request sent {got}"),
            )
            .with_details(json!({"daemon_protocol": PROTOCOL_VERSION, "request_protocol": got})),
            0.0,
        )));
    }
    serde_json::from_value::<Request>(v).map_err(|e| {
        Box::new(Response::failure(
            id,
            SumiError::parse(format!("malformed request: {e}")),
            0.0,
        ))
    })
}

fn write_response(stream: &mut UnixStream, resp: &Response) -> std::io::Result<()> {
    match write_frame(stream, resp) {
        Err(e) if e.kind() == std::io::ErrorKind::InvalidInput => {
            let err = SumiError::resource(format!("the response is too large to send: {e}"))
                .with_hint("Return less data; write large results to a file.");
            write_frame(stream, &Response::failure(resp.id.clone(), err, resp.ms))
        }
        other => other,
    }
}

fn serve_connection(mut stream: UnixStream, ctx: Arc<ConnCtx>) {
    let conn_id = ctx.next_conn.fetch_add(1, Ordering::SeqCst);
    if let Ok(clone) = stream.try_clone() {
        ctx.conns.lock().unwrap().insert(conn_id, clone);
    }
    connection_loop(&mut stream, &ctx);
    ctx.conns.lock().unwrap().remove(&conn_id);
}

/// Answered here for as long as the observer stays: the executor never hears of it.
fn observe(stream: &mut UnixStream, ctx: &ConnCtx, req: &Request) {
    let after = req.params["after"].as_u64().unwrap_or(0);
    let r = ctx.feed.observe(
        after,
        KEEPALIVE_INTERVAL,
        &|| ctx.stopping.load(Ordering::SeqCst),
        &mut |v| {
            let frame = v.map_or_else(Frame::keepalive_value, Frame::progress_value);
            write_frame(stream, &frame).is_ok()
        },
    );
    let e = r.err().unwrap_or_else(stopping_error);
    let _ = write_frame(stream, &Response::failure(req.id.clone(), e, 0.0));
}

fn connection_loop(stream: &mut UnixStream, ctx: &ConnCtx) {
    loop {
        let value = match read_frame(stream) {
            Ok(Some(v)) => v,
            Ok(None) => return,
            Err(e) => {
                let resp = Response::failure(
                    None,
                    SumiError::parse(format!("unreadable frame: {e}")),
                    0.0,
                );
                let _ = write_frame(stream, &resp);
                return;
            }
        };
        let req = match parse_request(value) {
            Ok(r) => r,
            Err(resp) => {
                if write_frame(stream, &*resp).is_err() {
                    return;
                }
                continue;
            }
        };
        if ctx.stopping.load(Ordering::SeqCst) {
            let _ = write_frame(stream, &Response::failure(req.id, stopping_error(), 0.0));
            return;
        }
        if req.cmd == "session.watch" {
            observe(stream, ctx, &req);
            return;
        }
        let (rtx, rrx) = channel::<Response>();
        let written = Arc::new(Written::default());
        ctx.busy.fetch_add(1, Ordering::SeqCst);
        let id = req.id.clone();
        let sent = ctx.tx.send(Job {
            req,
            reply: rtx,
            written: written.clone(),
        });
        if sent.is_err() {
            ctx.busy.fetch_sub(1, Ordering::SeqCst);
            let _ = write_frame(stream, &Response::failure(id, stopping_error(), 0.0));
            return;
        }
        let alive;
        loop {
            match rrx.recv_timeout(KEEPALIVE_INTERVAL) {
                Ok(resp) => {
                    alive = write_response(stream, &resp).is_ok();
                    break;
                }
                Err(RecvTimeoutError::Timeout) => {
                    if write_frame(stream, &Frame::keepalive_value()).is_err() {
                        alive = false;
                        break;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = write_frame(stream, &Response::failure(id, stopping_error(), 0.0));
                    alive = false;
                    break;
                }
            }
        }
        written.set(alive);
        ctx.busy.fetch_sub(1, Ordering::SeqCst);
        if !alive {
            return;
        }
    }
}

//! Test helpers for packages that talk to a daemon (CLI, MCP, e2e).

use serde_json::Value;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use sumi_core::runtime::RuntimeLayout;
use sumi_protocol::framing::{read_frame, write_frame};
use sumi_protocol::{Request, Response, SumiError};

/// Serve `daemon.sock` for `session` under `runtime` with a closure instead of a real daemon.
/// Each request is answered with `handler(request)`; the thread exits after a request whose
/// cmd is "session.close". Use it to test clients before the daemon exists.
pub fn serve_fake<F>(runtime: &RuntimeLayout, session: &str, handler: F) -> JoinHandle<()>
where
    F: Fn(&Request) -> Result<Value, SumiError> + Send + Sync + 'static,
{
    let path = runtime.socket_path(session);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(sumi_core::runtime::socket_address(&path).unwrap()).unwrap();
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { break };
            let mut stop = false;
            while let Ok(Some(v)) = read_frame(&mut conn) {
                let req: Request = match serde_json::from_value(v) {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = write_frame(
                            &mut conn,
                            &Response::failure(None, SumiError::parse(e.to_string()), 0.0),
                        );
                        continue;
                    }
                };
                let resp = match handler(&req) {
                    Ok(v) => Response::success(req.id.clone(), v, 0.0),
                    Err(e) => Response::failure(req.id.clone(), e, 0.0),
                };
                let _ = write_frame(&mut conn, &resp);
                if req.cmd == "session.close" {
                    stop = true;
                    break;
                }
            }
            if stop {
                break;
            }
        }
        let _ = std::fs::remove_file(&path);
    })
}

/// Run a real daemon (with any factory, e.g. sumi_core::mock::MockFactory) in a thread, and
/// wait until its socket accepts connections.
pub fn spawn_in_thread(
    args: crate::DaemonArgs,
    factory: Arc<dyn sumi_core::BackendFactory>,
) -> JoinHandle<sumi_core::SumiResult<()>> {
    let sock = args.runtime.socket_path(&args.session);
    let h = std::thread::spawn(move || crate::run_daemon(args, factory));
    wait_for_socket(&sock, std::time::Duration::from_secs(10));
    h
}

pub fn wait_for_socket(path: &Path, timeout: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < timeout {
        let Ok(addr) = sumi_core::runtime::socket_address(path) else {
            return false;
        };
        if std::os::unix::net::UnixStream::connect(addr).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ConnectOptions};
    use serde_json::json;

    #[test]
    fn fake_daemon_answers_client() {
        let dir = tempfile::tempdir().unwrap();
        let rt = RuntimeLayout::new(dir.path());
        let h = serve_fake(&rt, "t", |req| match req.cmd.as_str() {
            "session.ping" => Ok(json!({"pong": true})),
            "session.close" => Ok(json!({"closed": true})),
            other => Err(SumiError::unknown_command(other)),
        });
        let mut opts = ConnectOptions::new(rt.clone(), "t");
        opts.spawn = false;
        let mut c = Client::connect(&opts).unwrap();
        assert_eq!(c.call("session.ping", json!({})).unwrap()["pong"], true);
        assert_eq!(
            c.call("nope", json!({})).unwrap_err().code,
            sumi_protocol::ErrorCode::UnknownCommand
        );
        c.call("session.close", json!({})).unwrap();
        h.join().unwrap();
    }
}

//! Session daemon and client library. Public API: [`DaemonArgs`], [`run_daemon`],
//! [`HostFactory`], `client::*`, `watch::*`, `testing::*`.

pub mod client;
mod commands;
mod conn;
mod history;
mod script;
mod server;
mod session;
pub mod testing;
mod util;
pub mod watch;

use std::sync::Arc;
use std::time::Duration;
use sumi_core::runtime::RuntimeLayout;
use sumi_core::*;

#[derive(Debug, Clone)]
pub struct DaemonArgs {
    pub runtime: RuntimeLayout,
    pub session: String,
    /// Park (checkpoint + exit) after this long without a request. Default 10 min; 0 disables.
    pub idle_timeout: Duration,
    /// Undo history depth. Default 20.
    pub undo_depth: usize,
}

impl DaemonArgs {
    /// Defaults, overridden by `SUMI_IDLE_TIMEOUT_SECS` and `SUMI_UNDO_DEPTH` when set.
    pub fn new(runtime: RuntimeLayout, session: &str) -> Self {
        let env_u64 = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
        Self {
            runtime,
            session: session.to_string(),
            idle_timeout: Duration::from_secs(env_u64("SUMI_IDLE_TIMEOUT_SECS").unwrap_or(600)),
            undo_depth: env_u64("SUMI_UNDO_DEPTH").unwrap_or(20) as usize,
        }
    }
}

/// Serve one session until session.close, idle parking, or a fatal error. Runs in the calling
/// thread (no fork/setsid: the spawner detaches). Creates the session directory, takes
/// For the daemon process, which outlives its starter: close what it inherited beyond its standard
/// three. A caller's descriptors left open across exec (a shell's, `make`'s) would keep whoever
/// reads them waiting until the daemon ends. Runs before anything is opened.
pub fn drop_inherited_fds() {
    // SAFETY: plain calls; a descriptor that is not open only makes close fail.
    let max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) }.clamp(256, 1 << 16) as i32;
    for fd in 3..max {
        // SAFETY: as above.
        unsafe { libc::close(fd) };
    }
}

/// `daemon.lock` (fails with INVALID_STATE if another daemon holds it), binds `daemon.sock`,
/// writes `daemon.pid` and `manifest.json`, and restores a parked checkpoint if the manifest
/// says so. Removes the socket and pid file on exit.
pub fn run_daemon(args: DaemonArgs, factory: Arc<dyn BackendFactory>) -> SumiResult<()> {
    server::run(args, factory)
}

/// The production factory: GIMP and Inkscape backends.
pub struct HostFactory;

impl BackendFactory for HostFactory {
    fn create(&self, kind: BackendKind, env: &BackendEnv) -> SumiResult<Box<dyn Backend>> {
        Ok(match kind {
            BackendKind::Gimp => Box::new(sumi_gimp::GimpBackend::new(env.clone())),
            BackendKind::Inkscape => Box::new(sumi_inkscape::InkscapeBackend::new(env.clone())),
        })
    }
}

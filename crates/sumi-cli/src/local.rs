//! Commands answered in this process: guide, describe, search, session.list, stop_all, doctor.

use serde_json::{Value, json};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sumi_core::default_binary;
use sumi_core::runtime::RuntimeLayout;
use sumi_daemon::client;
use sumi_protocol::{SumiError, SumiResult};
use sumi_spec::{Registry, describe, guide, search};

/// What a local command prints.
pub enum Output {
    Text(String),
    Json(Value),
}

pub fn category_index(_reg: &Registry) -> String {
    sumi_spec::describe::category_index()
}

pub fn errors_text() -> String {
    sumi_spec::describe::errors_text()
}

pub fn help_text(reg: &Registry) -> String {
    format!(
        "sumi {} - warm headless GIMP and Inkscape sessions for agents\n\n\
Usage: sumi [--session NAME] [--runtime-dir DIR] [--no-spawn] [--pretty] <command> [--key value ...] [--json '{{...}}']\n\
       sumi script FILE|- [--root DIR] [--module_paths DIR:DIR] [--params JSON] [--timeout_ms N] [--rollback]   (script.run)\n\
       sumi guide [topic] | describe <command> [--full] | describe --errors | search <words> | doctor\n\
       sumi <command> --help     one command's parameters\n\n\
Session: --session, else $SUMI_SESSION, else 'default'. Values parse as JSON when the schema type is\n\
not a string (--width 640, --points '[[0,0],[5,5]]'); a bare --flag is true. Relative paths are sent\n\
absolute. stdout is one JSON document (the result, or {{\"ok\":false,\"error\":...}}); exit 0 ok, 1 failure,\n\
2 usage, 3 not found, 4 permission, 5 state, 6 host.\n\n{}",
        env!("CARGO_PKG_VERSION"),
        category_index(reg)
    )
}

pub fn unknown_command(reg: &Registry, name: &str) -> SumiError {
    if let Some(("fs" | "svg", _)) = name.split_once('.') {
        return SumiError::unknown_command(name).with_hint(
            "That is a function scripts have, not a command: see `sumi guide Scripts` (fs) and `sumi guide Inkscape` (svg).",
        );
    }
    let near = search::nearest(reg, name);
    let hint = if near.is_empty() {
        "Run `sumi --help` or `sumi search <words>`.".to_string()
    } else {
        format!(
            "Did you mean: {}? (`sumi search <words>` finds commands.)",
            near.join(", ")
        )
    };
    SumiError::unknown_command(name).with_hint(hint)
}

pub fn guide_cmd(params: &Value) -> SumiResult<Output> {
    match params["topic"].as_str() {
        None => Ok(Output::Text(guide::guide().to_string())),
        Some(t) => guide::topic(t).map(Output::Text).ok_or_else(|| {
            SumiError::not_found(format!("no guide topic '{t}'"))
                .with_hint(format!("Topics: {}.", guide::topics().join(", ")))
        }),
    }
}

pub fn describe_cmd(reg: &Registry, params: &Value) -> SumiResult<Output> {
    let name = params["command"].as_str().unwrap_or_default();
    let spec = reg.get(name).ok_or_else(|| unknown_command(reg, name))?;
    if params["full"].as_bool().unwrap_or(false) {
        Ok(Output::Json(describe::full_value(spec)))
    } else {
        Ok(Output::Text(describe::short_text(spec)))
    }
}

pub fn search_cmd(reg: &Registry, params: &Value) -> SumiResult<Output> {
    let q = params["query"].as_str().unwrap_or_default();
    let hits = search::search(reg, q);
    if hits.is_empty() {
        return Ok(Output::Text(format!(
            "no commands match '{q}'; `sumi --help` lists them all. {}\n",
            search::ELSEWHERE
        )));
    }
    let mut s = String::new();
    for h in hits {
        s.push_str(&format!("{:<22} {}\n", h.name, h.summary));
    }
    Ok(Output::Text(s))
}

pub fn session_list(rt: &RuntimeLayout, params: &Value) -> SumiResult<Output> {
    let all = params.get("all").and_then(Value::as_bool).unwrap_or(false);
    let (sessions, hidden) = client::visible_sessions(rt, all);
    Ok(Output::Json(
        json!({"sessions": sessions, "hidden": hidden}),
    ))
}

pub fn stop_all(rt: &RuntimeLayout) -> SumiResult<Output> {
    Ok(Output::Json(json!({"stopped": client::stop_all(rt)?})))
}

fn version_of(bin: &Path) -> Result<String, String> {
    // Inkscape writes a profile even for --version; one of its own keeps the check from leaving anything.
    let scratch = std::env::temp_dir().join(format!("sumi-doctor-{}", std::process::id()));
    let found = version_in(bin, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    found
}

fn version_in(bin: &Path, scratch: &Path) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    cmd.arg("--version")
        .env("INKSCAPE_PROFILE_DIR", scratch.join("profile"))
        .env("XDG_DATA_HOME", scratch.join("data"))
        // Concurrent Inkscape instances crash while registering on the session bus.
        .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Ok(Some(home)) =
        sumi_core::sys::host_home(&scratch.join("home"), sumi_core::sys::home().as_deref())
    {
        cmd.env("HOME", home);
    }
    let mut child = sumi_core::sys::spawn(&mut cmd, sumi_core::sys::Spawn::default())
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} --version timed out", bin.display()));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    let mut out = String::new();
    if let Some(mut so) = child.stdout.take() {
        let _ = so.read_to_string(&mut out);
    }
    out.lines()
        .next()
        .map(str::to_string)
        .filter(|l| !l.is_empty())
        .ok_or_else(|| format!("{} printed no version", bin.display()))
}

fn host_check(name: &str, bin: &Path, expect: &str) -> Value {
    match version_of(bin) {
        Ok(line) => {
            let ver = line
                .split_whitespace()
                .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))
                .unwrap_or("");
            let note = if ver.starts_with(expect) {
                String::new()
            } else {
                format!(" (expected {expect}.x)")
            };
            json!({"name": name, "ok": true,
                   "detail": format!("{} - {line}{note}", bin.display())})
        }
        Err(e) => json!({"name": name, "ok": false, "detail": e}),
    }
}

fn potrace_check(bin: &Path) -> Value {
    match version_of(bin) {
        Ok(line) if line.starts_with("potrace 1.") => json!({"name": "potrace", "ok": true,
            "optional": true, "detail": format!("{} - {line} (inkscape.trace available)", bin.display())}),
        Ok(line) => json!({"name": "potrace", "ok": false, "optional": true,
            "detail": format!("{} is not potrace 1.x ({line}); inkscape.trace is unavailable", bin.display())}),
        Err(e) => json!({"name": "potrace", "ok": false, "optional": true,
        "detail": format!("{e}; inkscape.trace is unavailable ({})", if cfg!(windows) {
            "get potrace.exe from potrace.sourceforge.net and put it on PATH, or set SUMI_POTRACE_BINARY"
        } else {
            "install potrace, e.g. `pacman -S potrace`, `apt install potrace` or `brew install potrace`, or set SUMI_POTRACE_BINARY"
        })}),
    }
}

/// Reports how much room there is; warnings do not fail the check, they are advice.
fn memory_check(rt: &RuntimeLayout) -> Value {
    use sumi_core::memory::{self, MemoryPolicy, human};
    let m = MemoryPolicy::from_env();
    let room = m.tightest();
    let swap = memory::host_tmp_dir(rt, "doctor");
    let mut detail = format!(
        "{} of {} available ({})",
        human(room.available),
        human(room.limit),
        if room.capped {
            "a limit sumi runs under"
        } else {
            "this machine"
        }
    );
    if m.guarded() {
        detail.push_str(&format!(
            "; sumi stops a step of its own before less than {} is left (kernel backstop: {})",
            human(room.reserve),
            m.backstop()
        ));
    }
    if let Some(l) = m.session_limit {
        detail.push_str(&format!("; a session may use {}", human(l)));
    }
    let disk = sumi_core::disk::Volume::of(swap.parent().unwrap_or(&swap));
    if let Some(v) = &disk {
        detail.push_str(&format!(
            "; GIMP swap files go to {}, {} of {} free there",
            v.dir.display(),
            human(v.free),
            human(v.total)
        ));
        detail.push_str(&format!(" (at least {} needed)", human(m.disk_headroom())));
    }
    json!({
        "name": "memory", "ok": true, "optional": true, "detail": detail,
        "available_bytes": room.available, "limit_bytes": room.limit, "reserve_bytes": room.reserve,
        "limit_is": if room.capped { "cgroup" } else { "machine" },
        "disk": disk.map(|v| v.info()),
        "open_sessions": m.state.sessions(),
        "warnings": memory::warnings(&m, rt, &swap),
    })
}

fn fc_list_check(bin: &Path) -> Value {
    // fc-list prints its version on stderr, so only the file is checked.
    let ok = bin.is_absolute() && bin.is_file();
    let detail = if ok {
        format!(
            "{} (inkscape.font.list and text warnings available)",
            bin.display()
        )
    } else {
        format!(
            "{} is not there; inkscape.font.list is unavailable (install fontconfig or set SUMI_FC_LIST_BINARY)",
            bin.display()
        )
    };
    json!({"name": "fc-list", "ok": ok, "optional": true, "detail": detail})
}

pub fn doctor(rt: &RuntimeLayout) -> SumiResult<(Value, bool)> {
    let runtime = match std::fs::create_dir_all(rt.sessions_dir()) {
        Ok(()) => json!({"name": "runtime", "ok": true, "detail": rt.root.display().to_string()}),
        Err(e) => json!({"name": "runtime", "ok": false,
                         "detail": format!("{}: {e}", rt.root.display())}),
    };
    let checks = vec![
        runtime,
        host_check("gimp", &default_binary("SUMI_GIMP_BINARY"), "3.2"),
        host_check("inkscape", &default_binary("SUMI_INKSCAPE_BINARY"), "1.4"),
        potrace_check(&default_binary("SUMI_POTRACE_BINARY")),
        memory_check(rt),
        fc_list_check(&default_binary("SUMI_FC_LIST_BINARY")),
    ];
    // Optional checks back single features, so their absence does not fail the check.
    let ok = checks
        .iter()
        .all(|c| c["ok"] == json!(true) || c["optional"] == json!(true));
    Ok((json!({"ok": ok, "checks": checks}), ok))
}

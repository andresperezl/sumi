//! `sumi` entry point. The daemon client and MCP configurations rely on these command lines:
//! `sumi daemon --session NAME --runtime-dir DIR` and
//! `sumi mcp [--session NAME] [--runtime-dir DIR] [--no-output-schema] [--no-card]`.

mod local;
mod params;

use local::Output;
use serde_json::{Map, Value, json};
use std::io::Read;
use std::process::ExitCode;
use std::sync::Arc;
use sumi_core::runtime::{DEFAULT_SESSION, RuntimeLayout, SESSION_ENV};
use sumi_daemon::{client, watch};
use sumi_protocol::{ErrorCode, SumiError, SumiResult};
use sumi_spec::{Registry, Scope, describe, validator};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn runtime(args: &[String]) -> RuntimeLayout {
    flag(args, "--runtime-dir")
        .map(RuntimeLayout::new)
        .unwrap_or_else(RuntimeLayout::from_env)
}

#[derive(Default)]
struct Globals {
    session: Option<String>,
    runtime_dir: Option<String>,
    no_spawn: bool,
    pretty: bool,
}

/// A reader that stops early, like `| head`, is not an error.
fn put(text: &str) {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes()).and_then(|()| o.flush());
}

/// Whether somebody still reads.
fn put_line(v: &Value) -> bool {
    use std::io::Write;
    let mut o = std::io::stdout().lock();
    o.write_all(format!("{v}\n").as_bytes())
        .and_then(|()| o.flush())
        .is_ok()
}

fn emit(v: &Value, pretty: bool) {
    let s = if pretty {
        serde_json::to_string_pretty(v)
    } else {
        serde_json::to_string(v)
    };
    put(&(s.unwrap_or_else(|_| "null".into()) + "\n"));
}

/// A SCRIPT_ERROR whose uncaught host call failed takes the status of that cause.
fn exit_status(e: &SumiError) -> i32 {
    e.details
        .get("cause")
        .and_then(|c| c.get("code"))
        .and_then(|c| serde_json::from_value::<ErrorCode>(c.clone()).ok())
        .filter(|_| e.code == ErrorCode::ScriptError)
        .unwrap_or(e.code)
        .exit_code()
}

/// Names from documents and files end up in messages; none of them may steer the terminal.
fn printable(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            let steers = c.is_control() && c != '\n' && c != '\t';
            let escaped = steers.then(|| c.escape_default());
            escaped.into_iter().flatten().chain((!steers).then_some(c))
        })
        .collect()
}

fn fail(e: &SumiError, pretty: bool) -> ExitCode {
    emit(&json!({"ok": false, "error": e}), pretty);
    eprintln!("error: {}: {}", e.code, printable(&e.message));
    if let Some(h) = &e.fix_hint {
        eprintln!("fix: {}", printable(h));
    }
    ExitCode::from(exit_status(e) as u8)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut g = Globals::default();
    // Global options come before the command.
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a, None),
        };
        match name {
            "--session" | "--runtime-dir" => {
                let v = inline.or_else(|| {
                    i += 1;
                    args.get(i).cloned()
                });
                let Some(v) = v else {
                    return fail(
                        &SumiError::validation(format!("{name} needs a value")),
                        g.pretty,
                    );
                };
                if name == "--session" {
                    g.session = Some(v)
                } else {
                    g.runtime_dir = Some(v)
                }
            }
            "--no-spawn" => g.no_spawn = true,
            "--pretty" => g.pretty = true,
            "--version" | "-V" => {
                put(concat!("sumi ", env!("CARGO_PKG_VERSION"), "\n"));
                return ExitCode::SUCCESS;
            }
            "--help" | "-h" | "help" => {
                put(&local::help_text(Registry::global()));
                return ExitCode::SUCCESS;
            }
            _ => break,
        }
        i += 1;
    }
    let Some(cmd) = args.get(i).cloned() else {
        put(&local::help_text(Registry::global()));
        return ExitCode::SUCCESS;
    };
    let rest = &args[i + 1..];

    if cmd == "daemon" || cmd == "mcp" {
        let mut fwd: Vec<String> = vec![cmd.clone()];
        if let Some(s) = &g.session {
            fwd.extend(["--session".into(), s.clone()]);
        }
        if let Some(d) = &g.runtime_dir {
            fwd.extend(["--runtime-dir".into(), d.clone()]);
        }
        fwd.extend(rest.iter().cloned());
        return match run_hidden(&fwd) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e, g.pretty),
        };
    }

    match run_command(&cmd, rest, &mut g) {
        Ok(code) => code,
        Err(e) => fail(&e, g.pretty),
    }
}

fn run_hidden(args: &[String]) -> SumiResult<()> {
    match args.first().map(String::as_str) {
        Some("daemon") => {
            if args.iter().any(|a| a == "--help" || a == "-h") {
                println!(
                    "sumi daemon --session NAME [--runtime-dir DIR]\nServes one session. Started by sumi itself; you do not need to run it."
                );
                return Ok(());
            }
            sumi_core::sys::drop_inherited_handles();
            let session = flag(args, "--session").unwrap_or_else(|| DEFAULT_SESSION.into());
            sumi_daemon::run_daemon(
                sumi_daemon::DaemonArgs::new(runtime(args), &session),
                Arc::new(sumi_daemon::HostFactory),
            )
        }
        _ => sumi_mcp::run_stdio(sumi_mcp::McpArgs {
            runtime: runtime(args),
            default_session: flag(args, "--session"),
            no_output_schema: args.iter().any(|a| a == "--no-output-schema"),
            no_card: args.iter().any(|a| a == "--no-card"),
        }),
    }
}

fn run_command(cmd: &str, rest: &[String], g: &mut Globals) -> SumiResult<ExitCode> {
    let reg = Registry::global();
    let cmd = if cmd == "script" { "script.run" } else { cmd };
    let spec = reg
        .get(cmd)
        .ok_or_else(|| local::unknown_command(reg, cmd))?;

    // `describe --errors` is a CLI-level view, not a registry param.
    if cmd == "describe" && rest.iter().any(|a| a == "--errors") {
        put(&local::errors_text());
        return Ok(ExitCode::SUCCESS);
    }

    let parsed = params::parse(Some(spec), rest)?;
    g.pretty |= parsed.pretty;
    g.no_spawn |= parsed.no_spawn;
    g.session = parsed.session.clone().or(g.session.take());
    g.runtime_dir = parsed.runtime_dir.clone().or(g.runtime_dir.take());
    if parsed.help {
        put(&describe::short_text(spec));
        return Ok(ExitCode::SUCCESS);
    }
    let mut p = parsed.params;

    // Positional arguments of the shorthand forms.
    let pos = &parsed.positionals;
    let positional_key = match cmd {
        "script.run" => Some(("path", false)),
        "guide" => Some(("topic", true)),
        "describe" => Some(("command", false)),
        "search" => Some(("query", true)),
        _ => None,
    };
    match positional_key {
        Some(_) if pos.is_empty() => {}
        Some((key, join)) => {
            if !join && pos.len() > 1 {
                return Err(SumiError::validation(format!(
                    "unexpected argument '{}'",
                    pos[1]
                )));
            }
            let value = pos.join(" ");
            if cmd == "script.run" && value == "-" {
                let mut code = String::new();
                std::io::stdin()
                    .read_to_string(&mut code)
                    .map_err(|e| SumiError::io(format!("reading script from stdin: {e}")))?;
                p.insert("code".into(), Value::String(code));
            } else {
                p.insert(key.into(), Value::String(value));
            }
        }
        None if !pos.is_empty() => {
            return Err(SumiError::validation(format!(
                "unexpected argument '{}'; parameters are --key value",
                pos[0]
            ))
            .with_hint(format!("Run `sumi describe {cmd}`.")));
        }
        None => {}
    }

    if cmd == "describe" && !p.contains_key("command") {
        put(&local::category_index(reg));
        return Ok(ExitCode::SUCCESS);
    }

    let cwd = std::env::current_dir().map_err(|e| SumiError::io(format!("current dir: {e}")))?;
    params::absolutize_paths(spec, &mut p, &cwd);
    let params = Value::Object(p);
    // The daemon checks the rest: it knows first whether the session is of the right kind.
    if spec.scope == Scope::Local {
        validator::check(spec, &params)?;
    }

    let rt = g
        .runtime_dir
        .clone()
        .map(RuntimeLayout::new)
        .unwrap_or_else(RuntimeLayout::from_env);

    let session = g
        .session
        .clone()
        .or_else(|| std::env::var(SESSION_ENV).ok().filter(|s| !s.is_empty()));

    if spec.scope == Scope::Local {
        let out = match cmd {
            "guide" => local::guide_cmd(&params)?,
            "describe" => local::describe_cmd(reg, &params)?,
            "search" => local::search_cmd(reg, &params)?,
            "session.list" => local::session_list(&rt, &params)?,
            "session.stop_all" => local::stop_all(&rt)?,
            "session.history" => {
                let session = session.as_deref().unwrap_or(DEFAULT_SESSION);
                Output::Json(watch::history(&rt, session, &params)?)
            }
            "session.watch" => {
                if params["all"] == true && g.session.is_some() {
                    return Err(SumiError::validation("pass --all or --session, not both"));
                }
                let one = session.as_deref().unwrap_or(DEFAULT_SESSION);
                let only = (params["all"] != true).then_some(one);
                watch::watch(&rt, only, &mut |v| put_line(v))?;
                return Ok(ExitCode::SUCCESS);
            }
            "doctor" => {
                let (v, ok) = local::doctor(&rt)?;
                emit(&v, g.pretty);
                return Ok(if ok {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(sumi_protocol::error::EXIT_HOST as u8)
                });
            }
            other => return Err(SumiError::not_implemented(other)),
        };
        match out {
            Output::Text(t) => {
                put(&t);
                if !t.ends_with('\n') {
                    put("\n");
                }
            }
            Output::Json(v) => emit(&v, g.pretty),
        }
        return Ok(ExitCode::SUCCESS);
    }

    let session = session
        .or_else(|| sumi_spec::lookup_session(cmd))
        .unwrap_or_else(|| DEFAULT_SESSION.to_string());
    let origin = client::origin_from_env();
    let result = client::run(&rt, &session, g.no_spawn, cmd, params, origin, &mut |p| {
        eprintln!(
            "{}",
            Value::Object(Map::from_iter([("progress".into(), p)]))
        );
    })?;
    emit(&result, g.pretty);
    // The round stands, so the status stays 0; a build script should still see it.
    if let Some(e) = result["post"].get("error") {
        let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
        eprintln!(
            "warning: the round was committed but post failed: {}: {}",
            s(&e["code"]),
            printable(&s(&e["message"]))
        );
    }
    Ok(ExitCode::SUCCESS)
}

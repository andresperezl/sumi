//! Native functions handed to the JS core. Errors are thrown as plain objects marked
//! `__sumi: true`; the JS side turns them into catchable `Error`s.

use crate::state::Shared;
use rquickjs::{ArrayBuffer, Ctx, Function, Object, Result, TypedArray, Value};
use serde_json::{Map, Value as Json};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use sumi_core::script::LogLine;
use sumi_protocol::{ErrorCode, SumiError};

pub fn sumi_error_json(e: &SumiError) -> Json {
    let mut m = Map::new();
    m.insert("code".into(), Json::String(e.code.as_str().into()));
    m.insert("message".into(), Json::String(e.message.clone()));
    if let Some(h) = &e.fix_hint {
        m.insert("fix_hint".into(), Json::String(h.clone()));
    }
    m.insert("retryable".into(), Json::Bool(e.retryable));
    if !e.details.is_null() {
        m.insert("details".into(), e.details.clone());
    }
    Json::Object(m)
}

pub fn throw<'js>(ctx: &Ctx<'js>, e: &SumiError) -> rquickjs::Error {
    let mut j = sumi_error_json(e);
    j.as_object_mut()
        .unwrap()
        .insert("__sumi".into(), Json::Bool(true));
    match ctx.json_parse(serde_json::to_string(&j).unwrap_or_default()) {
        Ok(v) => ctx.throw(v),
        Err(e) => e,
    }
}

const MAX_WARNINGS: usize = 20;

fn guard<'js, T>(ctx: &Ctx<'js>, r: std::result::Result<T, SumiError>) -> Result<T> {
    r.map_err(|e| throw(ctx, &e))
}

fn str_to_json(ctx: &Ctx<'_>, s: &str) -> Result<Json> {
    guard(
        ctx,
        serde_json::from_str(s).map_err(|e| SumiError::validation(format!("bad params JSON: {e}"))),
    )
}

pub fn build<'js>(ctx: &Ctx<'js>, shared: &Rc<Shared>) -> Result<Object<'js>> {
    let n = Object::new(ctx.clone())?;

    let s = shared.clone();
    n.set(
        "call",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: String, params: String| {
                let params = str_to_json(&ctx, &params)?;
                let _ = s.with_run(|r| r.host_calls += 1);
                let writes = s
                    .with_host(|h| h.writes(&name, &params))
                    .unwrap_or_default();
                for p in writes {
                    guard(&ctx, s.with_run(|r| r.fs.protect(&p)).and_then(|r| r))?;
                }
                let res = guard(
                    &ctx,
                    s.with_host(|h| {
                        catch_unwind(AssertUnwindSafe(|| h.call(&name, params))).unwrap_or_else(
                            |_| Err(SumiError::internal(format!("host panicked running {name}"))),
                        )
                    })
                    .and_then(|r| r)
                    .inspect_err(|e| {
                        if e.code == ErrorCode::HostCrashed {
                            let _ = s.with_run(|r| r.crash = Some(e.clone()));
                        }
                    }),
                )?;
                guard(
                    &ctx,
                    serde_json::to_string(&res)
                        .map_err(|e| SumiError::internal(format!("unserializable result: {e}"))),
                )
            },
        )?,
    )?;

    let s = shared.clone();
    n.set(
        "log",
        Function::new(ctx.clone(), move |level: String, msg: String| {
            let _ = s.with_run(|r| {
                if r.logs_truncated {
                    return;
                }
                if r.log_bytes + msg.len() > r.max_log_bytes {
                    r.logs_truncated = true;
                    return;
                }
                r.log_bytes += msg.len();
                r.logs.push(LogLine {
                    level,
                    message: msg,
                });
            });
        })?,
    )?;

    let s = shared.clone();
    n.set(
        "warn",
        Function::new(ctx.clone(), move |warning: String| {
            let _ = s.with_run(|r| {
                if let Ok(w) = serde_json::from_str(&warning)
                    && r.warnings.len() < MAX_WARNINGS
                    && !r.warnings.contains(&w)
                {
                    r.warnings.push(w);
                }
            });
        })?,
    )?;
    n.set(
        "lineBreaks",
        Function::new(ctx.clone(), |text: String| crate::linebreak::pieces(&text))?,
    )?;

    let s = shared.clone();
    n.set(
        "svgGen",
        Function::new(ctx.clone(), move || -> Option<f64> {
            s.with_host(|h| h.svg_generation().map(|g| g as f64))
                .ok()
                .flatten()
        })?,
    )?;
    let s = shared.clone();
    n.set(
        "svgText",
        Function::new(ctx.clone(), move || -> Option<String> {
            s.with_host(|h| h.svg_text().map(|t| t.to_string()))
                .ok()
                .flatten()
        })?,
    )?;
    let s = shared.clone();
    n.set(
        "svgReplace",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, text: String| {
            let r = s.with_host(|h| h.svg_replace(text)).and_then(|r| r);
            guard(&ctx, r.map(|g| g as f64))
        })?,
    )?;
    let s = shared.clone();
    n.set(
        "domParsed",
        Function::new(ctx.clone(), move || {
            s.dom_parses.set(s.dom_parses.get() + 1);
        })?,
    )?;

    macro_rules! fs_fn {
        ($name:literal, |$st:ident, $ctx:ident $(, $a:ident : $t:ty)*| $body:expr) => {{
            let s = shared.clone();
            n.set(
                $name,
                Function::new(ctx.clone(), move |$ctx: Ctx<'js> $(, $a: $t)*| {
                    let r = s
                        .with_run(|run| {
                            let $st = &mut run.fs;
                            $body
                        })
                        .and_then(|r| r);
                    guard(&$ctx, r)
                })?,
            )?;
        }};
    }

    fs_fn!("fsRead", |st, _c, p: String| st.read(&p));
    fs_fn!("fsExists", |st, _c, p: String| st.exists(&p));
    fs_fn!("fsStat", |st, _c, p: String| st
        .stat(&p)
        .map(|v| v.to_string()));
    fs_fn!("fsList", |st, _c, p: String| st
        .list(&p)
        .map(|v| v.to_string()));
    fs_fn!("fsWrite", |st, _c, p: String, data: String| st
        .write(&p, data.as_bytes()));
    fs_fn!("fsMkdir", |st, _c, p: String| st.mkdir(&p));
    fs_fn!("fsRemove", |st, _c, p: String| st.remove(&p));

    let s = shared.clone();
    n.set(
        "fsWriteBytes",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, p: String, data: ArrayBuffer<'js>| {
                // SAFETY: copied immediately; no JS runs while the slice is alive.
                let bytes = unsafe { data.as_bytes() }
                    .map(<[u8]>::to_vec)
                    .unwrap_or_default();
                let r = s.with_run(|run| run.fs.write(&p, &bytes)).and_then(|r| r);
                guard(&ctx, r)
            },
        )?,
    )?;
    let s = shared.clone();
    n.set(
        "fsReadBytes",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, p: String, offset: f64, length: f64| -> Result<Value<'js>> {
                let length = (length >= 0.0).then_some(length as u64);
                let r = s
                    .with_run(|run| run.fs.read_range(&p, offset as u64, length))
                    .and_then(|r| r);
                let bytes = guard(&ctx, r)?;
                Ok(TypedArray::<u8>::new(ctx.clone(), bytes)?.into_value())
            },
        )?,
    )?;

    Ok(n)
}

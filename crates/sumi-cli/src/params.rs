//! `--key value` parsing against a command's schema, `--json` merging, path absolutizing.

use serde_json::{Map, Value};
use std::path::{Component, Path, PathBuf};
use sumi_protocol::{SumiError, SumiResult};
use sumi_spec::CommandSpec;

#[derive(Debug, Default)]
pub struct Parsed {
    pub positionals: Vec<String>,
    pub params: Map<String, Value>,
    pub session: Option<String>,
    pub runtime_dir: Option<String>,
    pub no_spawn: bool,
    pub pretty: bool,
    pub help: bool,
}

fn types_of(prop: &Value) -> Vec<&str> {
    match &prop["type"] {
        Value::String(s) => vec![s.as_str()],
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

fn props(spec: Option<&CommandSpec>) -> Option<&Map<String, Value>> {
    spec.and_then(|s| s.params["properties"].as_object())
}

/// Resolve a flag name to a schema property (`timeout-ms` also matches `timeout_ms`).
fn resolve<'a>(spec: Option<&'a CommandSpec>, key: &str) -> Option<(&'a str, &'a Value)> {
    let props = props(spec)?;
    let underscored = key.replace('-', "_");
    props
        .get_key_value(key)
        .or_else(|| props.get_key_value(&underscored))
        .map(|(k, v)| (k.as_str(), v))
}

fn is_bool(prop: &Value) -> bool {
    types_of(prop) == ["boolean"]
}

/// Convert one raw flag value to the schema's type.
fn convert(key: &str, prop: &Value, raw: &str) -> SumiResult<Value> {
    let types = types_of(prop);
    let non_null: Vec<&&str> = types.iter().filter(|t| **t != "null").collect();
    let nullable = types.contains(&"null");
    if raw == "null" && nullable {
        return Ok(Value::Null);
    }
    if !types.is_empty() && non_null.iter().all(|t| **t == "string") {
        return Ok(Value::String(raw.to_string()));
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(v) => Ok(v),
        Err(_)
            if non_null.iter().all(|t| **t == "array")
                && prop["items"].get("x-sumi-path").is_some() =>
        {
            // A list of paths also accepts the shell-friendly `DIR:DIR` form.
            Ok(Value::Array(
                raw.split(':')
                    .filter(|p| !p.is_empty())
                    .map(|p| Value::String(p.to_string()))
                    .collect(),
            ))
        }
        Err(e) => {
            if types.is_empty() || types.contains(&"string") {
                Ok(Value::String(raw.to_string()))
            } else {
                Err(SumiError::validation(format!(
                    "--{key} expects JSON of type {}: {e}",
                    types.join("|")
                )))
            }
        }
    }
}

fn unknown_param(spec: &CommandSpec, key: &str) -> SumiError {
    let known = spec.param_names().join(", ");
    let known = if known.is_empty() {
        "none".to_string()
    } else {
        known
    };
    SumiError::validation(format!(
        "unknown parameter '--{key}' for {}; known: {known}",
        spec.name
    ))
    .with_hint(format!("Run `sumi describe {}`.", spec.name))
}

/// Split `args` into positionals, schema params and global options. `spec` is None before the
/// command is known (then every flag is global or an error).
pub fn parse(spec: Option<&CommandSpec>, args: &[String]) -> SumiResult<Parsed> {
    let mut out = Parsed::default();
    let mut json_base: Option<Map<String, Value>> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        let Some(flag) = arg.strip_prefix("--").filter(|f| !f.is_empty()) else {
            out.positionals.push(arg.clone());
            continue;
        };
        let (key, inline) = match flag.split_once('=') {
            Some((k, v)) => (k.to_string(), Some(v.to_string())),
            None => (flag.to_string(), None),
        };
        let found = resolve(spec, &key);
        let take_value = |i: &mut usize, bool_type: bool| -> Option<String> {
            if inline.is_some() {
                return inline.clone();
            }
            match args.get(*i) {
                Some(n) if bool_type => {
                    if n == "true" || n == "false" {
                        *i += 1;
                        Some(n.clone())
                    } else {
                        None
                    }
                }
                Some(n) if !n.starts_with("--") || n == "--" => {
                    *i += 1;
                    Some(n.clone())
                }
                _ => None,
            }
        };
        if key == "json" && found.is_none() {
            let raw = take_value(&mut i, false)
                .ok_or_else(|| SumiError::parse("--json needs an object argument"))?;
            match serde_json::from_str::<Value>(&raw) {
                Ok(Value::Object(m)) => {
                    json_base.get_or_insert_with(Map::new).extend(m);
                }
                Ok(_) => return Err(SumiError::parse("--json must be a JSON object")),
                Err(e) => return Err(SumiError::parse(format!("--json is not valid JSON: {e}"))),
            }
            continue;
        }
        if let Some((name, prop)) = found {
            let raw = take_value(&mut i, is_bool(prop));
            let v = match raw {
                None => Value::Bool(true),
                Some(r) => convert(name, prop, &r)?,
            };
            out.params.insert(name.to_string(), v);
            continue;
        }
        match key.as_str() {
            "pretty" => out.pretty = true,
            "no-spawn" => out.no_spawn = true,
            "help" => out.help = true,
            "session" => {
                out.session = Some(
                    take_value(&mut i, false)
                        .ok_or_else(|| SumiError::validation("--session needs a name"))?,
                )
            }
            "runtime-dir" => {
                out.runtime_dir = Some(
                    take_value(&mut i, false)
                        .ok_or_else(|| SumiError::validation("--runtime-dir needs a directory"))?,
                )
            }
            _ => {
                return Err(match spec {
                    Some(s) => unknown_param(s, &key),
                    None => SumiError::validation(format!("unknown option '--{key}'"))
                        .with_hint("Run `sumi --help`."),
                });
            }
        }
    }
    if let Some(mut base) = json_base {
        base.extend(std::mem::take(&mut out.params));
        out.params = base;
    }
    Ok(out)
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

fn absolutize(s: &str, cwd: &Path) -> String {
    let p = Path::new(s);
    if p.is_absolute() {
        s.to_string()
    } else {
        normalize(&cwd.join(p)).to_string_lossy().into_owned()
    }
}

/// Make relative `x-sumi-path` params (strings, or arrays of them) absolute against `cwd`.
pub fn absolutize_paths(spec: &CommandSpec, params: &mut Map<String, Value>, cwd: &Path) {
    let Some(props) = spec.params["properties"].as_object() else {
        return;
    };
    for (k, prop) in props {
        let Some(v) = params.get_mut(k) else { continue };
        if prop.get("x-sumi-path").is_some() {
            if let Value::String(s) = v {
                *s = absolutize(s, cwd);
            }
        } else if prop["items"].get("x-sumi-path").is_some()
            && let Value::Array(a) = v
        {
            for item in a {
                if let Value::String(s) = item {
                    *s = absolutize(s, cwd);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sumi_spec::Registry;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn typed_values() {
        let spec = Registry::global().get("script.run").unwrap();
        let p = parse(
            Some(spec),
            &args(&[
                "--timeout_ms",
                "500",
                "--rollback",
                "--code",
                "123",
                "--params",
                "{\"n\":1}",
            ]),
        )
        .unwrap();
        assert_eq!(p.params["timeout_ms"], json!(500));
        assert_eq!(p.params["rollback"], json!(true));
        assert_eq!(p.params["code"], json!("123"));
        assert_eq!(p.params["params"], json!({"n": 1}));
    }

    #[test]
    fn path_lists_accept_colon_separated_dirs() {
        let spec = Registry::global().get("script.run").unwrap();
        let p = parse(Some(spec), &args(&["--module_paths", "lib:../shared"])).unwrap();
        assert_eq!(p.params["module_paths"], json!(["lib", "../shared"]));
        let p = parse(Some(spec), &args(&["--module_paths", "[\"a\"]"])).unwrap();
        assert_eq!(p.params["module_paths"], json!(["a"]));
        // Non-path arrays still need JSON.
        let pts = Registry::global().get("gimp.select.polygon").unwrap();
        assert!(parse(Some(pts), &args(&["--points", "1:2"])).is_err());
    }

    #[test]
    fn json_merges_and_flags_win() {
        let spec = Registry::global().get("script.run").unwrap();
        let p = parse(
            Some(spec),
            &args(&[
                "--json",
                "{\"timeout_ms\":1,\"code\":\"x\"}",
                "--timeout-ms=7",
            ]),
        )
        .unwrap();
        assert_eq!(p.params["timeout_ms"], json!(7));
        assert_eq!(p.params["code"], json!("x"));
    }

    #[test]
    fn unknown_param_lists_known() {
        let spec = Registry::global().get("script.run").unwrap();
        let e = parse(Some(spec), &args(&["--bogus", "1"])).unwrap_err();
        assert!(e.message.contains("bogus") && e.message.contains("timeout_ms"));
    }

    #[test]
    fn relative_paths_become_absolute() {
        let spec = Registry::global().get("script.run").unwrap();
        let mut m = Map::new();
        m.insert("root".into(), json!("./a/../b"));
        let (cwd, abs) = match cfg!(windows) {
            true => (r"C:\cwd", r"C:\abs"),
            false => ("/cwd", "/abs"),
        };
        m.insert("module_paths".into(), json!(["m", abs]));
        absolutize_paths(spec, &mut m, Path::new(cwd));
        let under = |p: &str| Path::new(cwd).join(p).display().to_string();
        assert_eq!(m["root"], json!(under("b")));
        assert_eq!(m["module_paths"], json!([under("m"), abs]));
    }
}

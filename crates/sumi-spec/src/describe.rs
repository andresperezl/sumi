//! `sumi describe` renderings.

use crate::registry::Registry;
use crate::schema::{CommandSpec, Scope};
use serde_json::{Value, json};
use sumi_protocol::error::{EXIT_CODES, ErrorCode};

const MAX_ENUM_SHOWN: usize = 5;
const MAX_RESULT_KEYS: usize = 6;

/// Compact one-screen text: signature line, summary, first example, "More:" hint.
pub fn short_text(spec: &CommandSpec) -> String {
    let mut s = format!("{} {}\n{}\n", spec.name, signature(spec), spec.summary);
    if let Some(e) = spec.examples.first() {
        s.push_str(&format!("e.g. {}  ({})\n", e.params, e.note));
    }
    s.push_str(&format!(
        "More: sumi describe {} --full; sumi guide\n",
        spec.name
    ));
    s
}

/// Required params as `name:type`, then optional `name?:type`, then defaulted `name=default`,
/// then `-> {result keys}`. Each group keeps the schema's property order.
pub fn signature(spec: &CommandSpec) -> String {
    let required = required_names(&spec.params);
    let props = spec.params["properties"].as_object();
    let mut req = Vec::new();
    let mut opt = Vec::new();
    let mut def = Vec::new();
    for (k, v) in props.into_iter().flatten() {
        if required.contains(&k.as_str()) {
            req.push(format!("{k}:{}", short_schema(v)));
        } else if let Some(d) = v.get("default") {
            def.push(format!("{k}={d}"));
        } else {
            opt.push(format!("{k}?:{}", short_schema(v)));
        }
    }
    let parts: Vec<String> = req.into_iter().chain(opt).chain(def).collect();
    format!("{} -> {}", parts.join(" "), result_keys(&spec.result))
}

fn required_names(schema: &Value) -> Vec<&str> {
    schema["required"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

fn result_keys(result: &Value) -> String {
    let Some(props) = result["properties"].as_object() else {
        return "any".to_string();
    };
    let mut keys: Vec<&str> = props
        .keys()
        .map(String::as_str)
        .take(MAX_RESULT_KEYS)
        .collect();
    let more = props.len() > MAX_RESULT_KEYS;
    if more {
        keys.push("...");
    }
    format!("{{{}}}", keys.join(","))
}

/// Short type for a schema fragment: `str`, `int`, `num`, `bool`, `str|null`, `a|b|c` for small
/// enums, `[item]` for arrays, `{a,b}` for objects with known properties, `any` otherwise.
fn short_schema(v: &Value) -> String {
    if let Some(Value::Array(values)) = v.get("enum")
        && values.len() <= MAX_ENUM_SHOWN
    {
        return values
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join("|");
    }
    match v.get("type") {
        Some(Value::String(t)) => short_type(t, v),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .map(|t| short_type(t, v))
            .collect::<Vec<_>>()
            .join("|"),
        _ => "any".to_string(),
    }
}

fn short_type(t: &str, v: &Value) -> String {
    match t {
        "string" => "str".to_string(),
        "integer" => "int".to_string(),
        "number" => "num".to_string(),
        "boolean" => "bool".to_string(),
        "null" => "null".to_string(),
        "array" => match v.get("items") {
            Some(items) => format!("[{}]", short_schema(items)),
            None => "[..]".to_string(),
        },
        "object" => match v["properties"].as_object() {
            Some(props) if !props.is_empty() => {
                let names: Vec<&str> = props.keys().map(String::as_str).collect();
                format!("{{{}}}", names.join(","))
            }
            _ => "{..}".to_string(),
        },
        _ => "any".to_string(),
    }
}

/// Everything about the command as JSON (params/result schemas, examples, flags).
pub fn full_value(spec: &CommandSpec) -> Value {
    let mut v = json!(spec);
    // Short commands say everything in their summary.
    if spec.description.is_empty() {
        v["description"] = json!(spec.summary);
    }
    v
}

/// Every error code with its meaning, exit status, retry flag and default fix hint.
pub fn errors_text() -> String {
    let mut s = String::from("Exit status: ");
    let codes: Vec<String> = EXIT_CODES
        .iter()
        .map(|(n, what)| format!("{n} {what}"))
        .collect();
    s.push_str(&codes.join("; "));
    s.push_str(
        ". A SCRIPT_ERROR caused by a failed command exits with that command's status \
         (details.cause.code).\n\n",
    );
    for code in ErrorCode::ALL {
        let retry = if code.default_retryable() {
            ", retryable"
        } else {
            ""
        };
        s.push_str(&format!(
            "{} (exit {}{retry})\n  {}\n  fix: {}\n",
            code.as_str(),
            code.exit_code(),
            code.meaning(),
            code.default_fix_hint()
        ));
    }
    s
}

/// Non-local commands grouped by category, one line each.
pub fn category_index() -> String {
    let mut s = String::from("Commands by category (sumi describe <command> for parameters):\n");
    for (category, specs) in Registry::global().by_category() {
        let remote: Vec<&&CommandSpec> = specs.iter().filter(|s| s.scope != Scope::Local).collect();
        if remote.is_empty() {
            continue;
        }
        s.push_str(&format!("\n{category}\n"));
        for spec in remote {
            s.push_str(&format!("  {}  {}\n", spec.name, spec.summary));
        }
    }
    s
}

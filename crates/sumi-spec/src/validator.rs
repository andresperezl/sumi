//! JSON Schema subset validator for command params.
//!
//! Supported keywords: type (incl. arrays of types and "integer"), properties, required,
//! additionalProperties:false, enum, minimum, maximum, items, minItems, maxItems.
//! Unknown keywords (description, default, x-sumi-*) are ignored.

use crate::schema::CommandSpec;
use serde_json::{Value, json};
use sumi_protocol::{SumiError, SumiResult};

/// Every violation as "path: message"; empty when valid.
pub fn validate(params: &Value, schema: &Value) -> Vec<String> {
    let mut errs = Vec::new();
    walk(params, schema, "params", &mut errs);
    errs
}

/// VALIDATION_ERROR with details.errors and a hint naming `sumi describe <cmd>`.
pub fn check(spec: &CommandSpec, params: &Value) -> SumiResult<()> {
    let errs = validate(params, &spec.params);
    if errs.is_empty() {
        return Ok(());
    }
    Err(
        SumiError::validation(format!("{}: {}", spec.name, errs.join("; ")))
            .with_hint(format!(
                "Run `sumi describe {}` for the parameters.",
                spec.name
            ))
            .with_details(json!({"errors": errs})),
    )
}

fn type_ok(v: &Value, t: &str) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "null" => v.is_null(),
        "number" => v.is_number(),
        "integer" => {
            v.as_i64().is_some()
                || v.as_u64().is_some()
                || v.as_f64().is_some_and(|f| f.fract() == 0.0)
        }
        _ => true,
    }
}

fn walk(v: &Value, s: &Value, at: &str, errs: &mut Vec<String>) {
    if v.as_str().is_some_and(|v| v.contains('\0')) {
        errs.push(format!("{at}: contains a NUL character"));
        return;
    }
    let Some(s) = s.as_object() else { return };
    if let Some(t) = s.get("type") {
        let ok = match t {
            Value::String(t) => type_ok(v, t),
            Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_ok(v, t)),
            _ => true,
        };
        if !ok {
            let expected = match t {
                Value::Array(ts) => ts
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("|"),
                other => other.as_str().unwrap_or_default().to_string(),
            };
            errs.push(format!("{at}: expected {expected}, got {}", short(v)));
            return;
        }
    }
    if let Some(Value::Array(allowed)) = s.get("enum")
        && !allowed.iter().any(|a| same(a, v))
    {
        errs.push(format!(
            "{at}: {} is not one of {}",
            short(v),
            Value::Array(allowed.clone())
        ));
    }
    if let Some(n) = v.as_f64() {
        if let Some(min) = s.get("minimum").and_then(Value::as_f64)
            && n < min
        {
            errs.push(format!("{at}: {n} is below the minimum {min}"));
        }
        if let Some(max) = s.get("maximum").and_then(Value::as_f64)
            && n > max
        {
            errs.push(format!("{at}: {n} is above the maximum {max}"));
        }
    }
    if let Value::Array(items) = v {
        if let Some(min) = s.get("minItems").and_then(Value::as_u64)
            && (items.len() as u64) < min
        {
            errs.push(format!(
                "{at}: needs at least {min} items, got {}",
                items.len()
            ));
        }
        if let Some(max) = s.get("maxItems").and_then(Value::as_u64)
            && (items.len() as u64) > max
        {
            errs.push(format!(
                "{at}: allows at most {max} items, got {}",
                items.len()
            ));
        }
        if let Some(item_schema) = s.get("items") {
            for (i, it) in items.iter().enumerate() {
                walk(it, item_schema, &format!("{at}[{i}]"), errs);
            }
        }
    }
    if let Value::Object(map) = v {
        let props = s.get("properties").and_then(Value::as_object);
        if let Some(Value::Array(req)) = s.get("required") {
            for r in req.iter().filter_map(Value::as_str) {
                if !map.contains_key(r) {
                    errs.push(format!("{at}: missing required '{r}'"));
                }
            }
        }
        for (k, val) in map {
            match props.and_then(|p| p.get(k)) {
                Some(ps) => walk(val, ps, &format!("{at}.{k}"), errs),
                None if s.get("additionalProperties") == Some(&Value::Bool(false)) => {
                    let known: Vec<&str> = props
                        .map(|p| p.keys().map(String::as_str).collect())
                        .unwrap_or_default();
                    let known = if known.is_empty() {
                        "none".to_string()
                    } else {
                        known.join(", ")
                    };
                    errs.push(format!("{at}: unknown property '{k}' (known: {known})"));
                }
                None => {}
            }
        }
    }
}

/// JSON equality with numbers compared by value, so `2` and `2.0` match an enum entry.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 40 {
        let head: String = s.chars().take(40).collect();
        format!("{head}...")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;

    #[test]
    fn validates_basic_keywords() {
        let s = Registry::global().get("gimp.layer.new").unwrap();
        assert!(check(s, &json!({"name": "a", "opacity": 50})).is_ok());
        let e = check(s, &json!({"opacity": 500, "bogus": 1})).unwrap_err();
        let errs = e.details["errors"].as_array().unwrap();
        assert_eq!(errs.len(), 3, "{errs:?}");
        assert!(check(s, &json!({"name": "a", "mode": "nope"})).is_err());
        assert!(check(s, &json!({"name": "a", "width": 1.5})).is_err());
        assert!(check(s, &json!({"name": "a", "width": 2.0})).is_ok());
    }
}

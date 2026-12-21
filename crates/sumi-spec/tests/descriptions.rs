use serde_json::Value;
use sumi_spec::registry::Registry;

fn missing(at: &str, v: &Value, out: &mut Vec<String>) {
    if let Some(props) = v.get("properties").and_then(Value::as_object) {
        for (name, p) in props {
            let at = format!("{at}.{name}");
            if p["description"]
                .as_str()
                .is_none_or(|d| d.trim().is_empty())
            {
                out.push(at.clone());
            }
            missing(&at, p, out);
        }
    }
    match v {
        Value::Object(m) => m
            .iter()
            .filter(|(k, _)| *k != "properties")
            .for_each(|(_, v)| missing(at, v, out)),
        Value::Array(a) => a.iter().for_each(|v| missing(at, v, out)),
        _ => {}
    }
}

#[test]
fn every_parameter_is_described() {
    let mut out = Vec::new();
    for s in Registry::global().all() {
        missing(s.name, &s.params, &mut out);
    }
    assert!(out.is_empty(), "{}:\n{}", out.len(), out.join("\n"));
}

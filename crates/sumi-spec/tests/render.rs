//! Describe, search, guide and validator renderings.

use serde_json::{Value, json};
use sumi_protocol::ErrorCode;
use sumi_spec::describe::{category_index, errors_text, short_text, signature};
use sumi_spec::schema::b::{self, def, enm, int, num, obj};
use sumi_spec::schema::{CommandSpec, Scope, spec};
use sumi_spec::search::{nearest, search};
use sumi_spec::validator::{check, validate};
use sumi_spec::{Registry, guide};

fn reg() -> &'static Registry {
    Registry::global()
}

fn names(v: &[&CommandSpec]) -> Vec<&'static str> {
    v.iter().map(|s| s.name).collect()
}

fn synthetic(params: Value) -> CommandSpec {
    spec(
        "test.synthetic",
        Scope::Session,
        "test",
        "A test",
        "",
        params,
        b::empty(),
    )
}

#[test]
fn short_text_is_compact_for_key_commands() {
    for name in ["script.run", "gimp.layer.new", "inkscape.path.boolean"] {
        let s = reg().get(name).unwrap();
        let text = short_text(s);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() <= 12, "{name}: {} lines", lines.len());
        assert!(lines[0].starts_with(name), "{name}: {}", lines[0]);
        assert!(lines[0].contains(" -> "), "{name}: {}", lines[0]);
        assert!(lines.contains(&s.summary), "{name}");
        assert_eq!(
            lines.iter().filter(|l| l.starts_with("e.g. ")).count(),
            1,
            "{name}"
        );
        assert!(lines.last().unwrap().starts_with("More:"), "{name}");
    }
}

#[test]
fn signature_orders_required_optional_defaulted() {
    let s = synthetic(obj(
        vec![
            ("z", int("")),
            ("d", def(int(""), json!(1))),
            ("a", int("")),
        ],
        &["a"],
    ));
    let sig = signature(&s);
    let a = sig.find("a:int").unwrap();
    let z = sig.find("z?:int").unwrap();
    let d = sig.find("d=1").unwrap();
    assert!(a < z && z < d, "{sig}");
}

#[test]
fn signature_renders_nested_objects_and_small_enums() {
    let s = synthetic(obj(
        vec![
            ("mode", enm(&["a", "b", "c"], "")),
            ("big", enm(&["a", "b", "c", "d", "e", "f"], "")),
            ("box", obj(vec![("x", num("")), ("y", num(""))], &[])),
            ("maybe", json!({"type": ["string", "null"]})),
        ],
        &["mode"],
    ));
    let sig = signature(&s);
    assert!(sig.contains("mode:a|b|c"), "{sig}");
    assert!(sig.contains("big?:str"), "{sig}");
    assert!(sig.contains("box?:{x,y}"), "{sig}");
    assert!(sig.contains("maybe?:str|null"), "{sig}");
}

#[test]
fn real_signatures_put_required_first() {
    let sig = signature(reg().get("gimp.layer.new").unwrap());
    assert!(sig.starts_with("name:str "), "{sig}");
    assert!(sig.contains("width?:int"), "{sig}");
    assert!(sig.contains("x=0"), "{sig}");
    assert!(sig.contains("-> {"), "{sig}");
    let boolean = signature(reg().get("inkscape.path.boolean").unwrap());
    assert!(boolean.starts_with("op:str ids:[str]"), "{boolean}");
}

#[test]
fn search_ranks_expected_commands_first() {
    let blur = search(reg(), "blur");
    assert_eq!(blur[0].name, "gimp.filter.apply", "{:?}", names(&blur));

    let union = search(reg(), "union shapes");
    assert_eq!(
        union[0].name,
        "inkscape.path.boolean",
        "{:?}",
        names(&union)
    );

    let undo = search(reg(), "undo");
    assert!(
        names(&undo).contains(&"snapshot.undo"),
        "{:?}",
        names(&undo)
    );
    assert_eq!(undo[0].name, "snapshot.undo", "{:?}", names(&undo));
    for q in ["minify", "optimise svg", "optimize svg", "svgo", "clean"] {
        assert_eq!(search(reg(), q)[0].name, "doc.export", "{q}");
    }
    assert!(search(reg(), "   ").is_empty());
}

#[test]
fn nearest_suggests_close_names() {
    let n = nearest(reg(), "gimp.layer.nwe");
    assert!(n.contains(&"gimp.layer.new".to_string()), "{n:?}");
}

#[test]
fn validator_reports_each_violation_kind() {
    let s = reg().get("gimp.layer.new").unwrap();
    let errs = validate(&json!({"opacity": 500, "bogus": 1}), &s.params);
    assert!(
        errs.iter().any(|e| e.contains("missing required 'name'")),
        "{errs:?}"
    );
    assert!(
        errs.iter()
            .any(|e| e.contains("unknown property 'bogus'") && e.contains("known:")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|e| e.contains("above the maximum")),
        "{errs:?}"
    );

    let errs = validate(&json!({"name": 3}), &s.params);
    assert!(
        errs.iter()
            .any(|e| e.contains("params.name: expected string")),
        "{errs:?}"
    );

    assert!(check(s, &json!({"name": "a", "mode": "nope"})).is_err());
    let e = check(s, &json!({"name": "a", "width": 1.5})).unwrap_err();
    assert_eq!(e.code, ErrorCode::ValidationError);
    assert!(check(s, &json!({"name": "a", "width": 2.0})).is_ok());
}

#[test]
fn validator_checks_arrays_and_points() {
    let s = reg().get("inkscape.path.boolean").unwrap();
    assert!(
        validate(&json!({"op": "union", "ids": ["a"]}), &s.params)
            .iter()
            .any(|e| e.contains("at least 2 items"))
    );

    let sch = json!({"type": "array", "items": b::point()});
    assert!(validate(&json!([[0, 0], [5, 5]]), &sch).is_empty());
    let errs = validate(&json!([[0, 0], [5]]), &sch);
    assert!(
        errs.iter()
            .any(|e| e.starts_with("params[1]") && e.contains("at least 2")),
        "{errs:?}"
    );
    let errs = validate(&json!([[0, "x"]]), &sch);
    assert!(
        errs.iter().any(|e| e.starts_with("params[0][1]")),
        "{errs:?}"
    );
    let errs = validate(&json!([[0, 0, 0]]), &sch);
    assert!(errs.iter().any(|e| e.contains("at most 2")), "{errs:?}");
}

#[test]
fn validator_accepts_type_arrays_and_integral_floats() {
    let nullable = json!({"type": ["string", "null"]});
    assert!(validate(&Value::Null, &nullable).is_empty());
    assert!(validate(&json!("x"), &nullable).is_empty());
    assert!(!validate(&json!(1), &nullable).is_empty());

    let int_schema = json!({"type": "integer"});
    assert!(validate(&json!(2.0), &int_schema).is_empty());
    assert!(!validate(&json!(2.5), &int_schema).is_empty());
}

#[test]
fn validator_enum_matches_numbers_by_value() {
    let sch = json!({"enum": [1, 2, 3]});
    assert!(validate(&json!(2.0), &sch).is_empty());
    assert!(!validate(&json!(4), &sch).is_empty());
}

/// Small deterministic generator (xorshift) so the test needs no extra dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

fn random_value(schema: &Value, rng: &mut Rng) -> Value {
    if let Some(values) = schema["enum"].as_array() {
        return values[rng.below(values.len() as u64) as usize].clone();
    }
    let ty = match schema.get("type") {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Array(ts)) => {
            let picks: Vec<&str> = ts.iter().filter_map(Value::as_str).collect();
            picks[rng.below(picks.len() as u64) as usize].to_string()
        }
        _ => "any".to_string(),
    };
    match ty.as_str() {
        "object" => {
            let mut m = serde_json::Map::new();
            if let Some(props) = schema["properties"].as_object() {
                let required: Vec<&str> = schema["required"]
                    .as_array()
                    .map(|a| a.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                for (k, v) in props {
                    if required.contains(&k.as_str()) || rng.below(2) == 0 {
                        m.insert(k.clone(), random_value(v, rng));
                    }
                }
            }
            Value::Object(m)
        }
        "array" => {
            let min = schema["minItems"].as_u64().unwrap_or(0);
            let max = schema["maxItems"].as_u64().unwrap_or(min + 3);
            let n = min + rng.below(max.saturating_sub(min) + 1);
            Value::Array(
                (0..n)
                    .map(|_| random_value(&schema["items"], rng))
                    .collect(),
            )
        }
        "string" => json!(
            ["a", "x y", "/tmp/z.txt", "#808080", "gegl:gaussian-blur"][rng.below(5) as usize]
        ),
        "integer" | "number" => {
            let lo = schema["minimum"].as_f64().unwrap_or(0.0).ceil();
            let hi = schema["maximum"].as_f64().unwrap_or(lo + 100.0).floor();
            let v = lo + rng.below((hi - lo) as u64 + 1) as f64;
            if ty == "integer" {
                json!(v as i64)
            } else if v + 0.5 <= hi {
                json!(v + 0.5)
            } else {
                json!(v)
            }
        }
        "boolean" => json!(rng.below(2) == 0),
        "null" => Value::Null,
        _ => json!(1),
    }
}

#[test]
fn random_valid_params_pass_validation() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for s in reg().all() {
        for _ in 0..200 {
            let params = random_value(&s.params, &mut rng);
            let errs = validate(&params, &s.params);
            assert!(errs.is_empty(), "{} {params}: {errs:?}", s.name);
        }
    }
}

#[test]
fn errors_text_lists_every_code() {
    let text = errors_text();
    for code in ErrorCode::ALL {
        assert!(text.contains(code.as_str()), "{} missing", code.as_str());
    }
    assert_eq!(ErrorCode::ALL.len(), 18);
    assert!(text.contains("HOST_CRASHED (exit 6, retryable)"), "{text}");
}

#[test]
fn category_index_lists_each_remote_command_once() {
    let text = category_index();
    for s in reg().all() {
        let prefix = format!("  {}  ", s.name);
        let count = text.lines().filter(|l| l.starts_with(&prefix)).count();
        if s.scope == Scope::Local {
            assert_eq!(count, 0, "{} should not be listed", s.name);
        } else {
            assert_eq!(count, 1, "{}", s.name);
        }
    }
}

#[test]
fn guide_topics_select_sections() {
    let topics = guide::topics();
    assert!(topics.iter().any(|t| t == "Scripts"));
    assert!(guide::topic("Scripts").unwrap().starts_with("## Scripts"));
    assert!(guide::topic("scr").unwrap().starts_with("## Scripts"));
    assert!(guide::topic("nope-nothing").is_none());
    assert!(guide::topic("").is_none());
}

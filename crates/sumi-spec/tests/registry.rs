//! Invariants of the registry. If one of these fails, the registry (not the test) is wrong.

use serde_json::{Value, json};
use sumi_spec::validator::validate;
use sumi_spec::{DocAccess, Effect, Registry, Scope, ScriptAccess};

#[test]
fn names_are_namespaced_by_scope() {
    for s in Registry::global().all() {
        match s.scope {
            Scope::Gimp => assert!(s.name.starts_with("gimp."), "{}", s.name),
            Scope::Inkscape => assert!(s.name.starts_with("inkscape."), "{}", s.name),
            Scope::Session => assert!(
                !s.name.starts_with("gimp.") && !s.name.starts_with("inkscape."),
                "{}",
                s.name
            ),
            Scope::Local => {}
        }
        assert!(
            s.name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '.' || c == '_'),
            "{}",
            s.name
        );
        assert!(
            !s.summary.is_empty() && !s.summary.ends_with('.'),
            "{}",
            s.name
        );
    }
}

#[test]
fn params_are_closed_objects_with_known_required() {
    for s in Registry::global().all() {
        let p = &s.params;
        assert_eq!(p["type"], "object", "{}", s.name);
        assert_eq!(p["additionalProperties"], false, "{}", s.name);
        let props = p["properties"].as_object().unwrap();
        for r in p["required"].as_array().unwrap() {
            assert!(
                props.contains_key(r.as_str().unwrap()),
                "{} requires unknown {r}",
                s.name
            );
        }
        for (k, v) in props {
            if let Some(a) = v.get("x-sumi-path") {
                assert!(
                    matches!(a.as_str(), Some("read" | "write")),
                    "{}.{k}",
                    s.name
                );
                assert_eq!(v["type"], "string", "{}.{k}", s.name);
            }
        }
    }
}

#[test]
fn examples_validate() {
    for s in Registry::global().all() {
        for e in &s.examples {
            let errs = validate(&e.params, &s.params);
            assert!(errs.is_empty(), "{} example {}: {errs:?}", s.name, e.params);
        }
    }
}

#[test]
fn defaults_validate_against_their_own_schema() {
    for s in Registry::global().all() {
        for (k, v) in s.params["properties"].as_object().unwrap() {
            if let Some(d) = v.get("default") {
                let errs = validate(d, v);
                assert!(errs.is_empty(), "{}.{k} default {d}: {errs:?}", s.name);
            }
        }
    }
}

#[test]
fn flags_are_coherent() {
    let reg = Registry::global();
    for s in reg.all() {
        if s.scope == Scope::Local {
            assert_eq!(s.script, ScriptAccess::Refused, "{}", s.name);
        }
        if s.scope == Scope::Gimp {
            assert_eq!(s.doc_access, DocAccess::None, "{}", s.name);
        }
        if s.returns_image {
            assert!(
                s.result["properties"].get("path").is_some() || s.name == "script.run",
                "{} returns_image without path",
                s.name
            );
        }
        if s.effect == Effect::Mutate && s.scope == Scope::Inkscape {
            assert_eq!(s.doc_access, DocAccess::Write, "{}", s.name);
        }
    }
    for name in [
        "session.open",
        "session.new",
        "script.run",
        "render.preview",
        "snapshot.undo",
        "session.list",
    ] {
        assert!(reg.get(name).unwrap().mcp_tool, "{name}");
    }
    assert!(reg.get_by_mcp_name("render_preview").is_some());
}

#[test]
fn registry_size_is_pinned() {
    let reg = Registry::global();
    let count = |sc| reg.by_scope(sc).count();
    // Bump these only together with DESIGN.md §4.
    assert_eq!(count(Scope::Session), 17);
    assert_eq!(count(Scope::Gimp), 58);
    assert_eq!(count(Scope::Inkscape), 13);
    assert_eq!(count(Scope::Local), 8);
}

#[test]
fn guide_has_topics() {
    assert!(sumi_spec::guide::topics().iter().any(|t| t == "Scripts"));
    assert!(
        sumi_spec::guide::topic("script")
            .unwrap()
            .starts_with("## Scripts")
    );
    let _: Value = sumi_spec::describe::full_value(Registry::global().get("script.run").unwrap());
}

#[test]
fn trace_takes_no_binary_arguments_or_unknown_keys() {
    let spec = Registry::global().get("inkscape.trace").unwrap();
    assert_eq!(spec.params["properties"]["path"]["x-sumi-path"], "read");
    assert!(validate(&json!({"path": "/a.png"}), &spec.params).is_empty());
    assert!(
        validate(
            &json!({"path": "/a.png", "levels": [{"threshold": 0.2}]}),
            &spec.params
        )
        .is_empty()
    );
    for bad in [
        json!({"path": "/a.png", "binary": "/bin/sh"}),
        json!({"path": "/a.png", "potrace": "/bin/sh"}),
        json!({"path": "/a.png", "args": ["--help"]}),
        json!({"path": "/a.png", "output": "/tmp/x"}),
        json!({"path": "/a.png", "levels": [{"threshold": 0.2, "args": "-o x"}]}),
        json!({"path": "/a.png", "threshold": 2}),
        json!({"path": "/a.png", "turdsize": 2.5}),
        json!({"path": "/a.png", "source": "rgb"}),
        json!({"threshold": 0.5}),
    ] {
        assert!(
            !validate(&bad, &spec.params).is_empty(),
            "{bad} was accepted"
        );
    }
}

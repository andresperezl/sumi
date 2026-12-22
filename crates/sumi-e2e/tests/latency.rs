//! Scenario 6: warm round latencies (medians over several runs; bounds are generous).

use serde_json::json;
use sumi_e2e::*;

fn median(v: &mut [u128]) -> u128 {
    v.sort();
    v[v.len() / 2]
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn latency_table() {
    require_e2e!();
    let env = Env::new();
    let mut rows: Vec<(String, u128, u128)> = vec![];

    // Seed GIMP's profile in this runtime, then measure a warm start.
    let seed = env.run_args(
        "seed",
        &[
            "session.new",
            "--json",
            r#"{"backend":"gimp","width":64,"height":64}"#,
        ],
        120,
    );
    assert!(seed.ok(), "{}", seed.stdout);
    env.ok("seed", "session.close", json!({}));
    let mut gimp_new = vec![];
    for i in 0..3 {
        let o = env.cmd(
            &format!("gn{i}"),
            "session.new",
            json!({"backend":"gimp","width":800,"height":600}),
        );
        assert!(o.ok(), "{}", o.stdout);
        gimp_new.push(o.ms);
        env.ok(&format!("gn{i}"), "session.close", json!({}));
    }
    rows.push((
        "session.new gimp (profile seeded)".into(),
        median(&mut gimp_new.clone()),
        5000,
    ));
    let mut ink_new = vec![];
    for i in 0..3 {
        let o = env.cmd(
            &format!("in{i}"),
            "session.new",
            json!({"backend":"inkscape","width":800,"height":600}),
        );
        assert!(o.ok(), "{}", o.stdout);
        ink_new.push(o.ms);
        env.ok(&format!("in{i}"), "session.close", json!({}));
    }
    rows.push((
        "session.new inkscape".into(),
        median(&mut ink_new.clone()),
        // macOS takes longer to start Inkscape.
        if cfg!(target_os = "macos") {
            3000
        } else {
            1000
        },
    ));

    // Warm GIMP round: one op + a 512 px preview.
    env.ok(
        "g",
        "session.new",
        json!({"backend":"gimp","width":1024,"height":768}),
    );
    let mut g = vec![];
    for i in 0..6 {
        let code = format!(
            "gimp.text.new({{text:'round {i}', x:{}, y:40, size:60, color:'#c03020'}}); return 1;",
            i * 40
        );
        let o = env.script("g", &code, Some(json!({"preview":{"max_size":512}})));
        assert!(o.ok(), "{}", o.stdout);
        assert_preview(&o.json);
        if i > 0 {
            g.push(o.ms);
        }
    }
    rows.push((
        "gimp round (1 op + 512px preview)".into(),
        median(&mut g.clone()),
        500,
    ));

    // Warm Inkscape round.
    env.ok(
        "i",
        "session.new",
        json!({"backend":"inkscape","width":800,"height":600}),
    );
    let mut ik = vec![];
    for i in 0..6 {
        let code = format!(
            "svg.el('rect',{{x:{},y:10,width:20,height:20,fill:'#c33'}}); return 1;",
            i * 30
        );
        let o = env.script("i", &code, Some(json!({"preview":{"max_size":512}})));
        assert!(o.ok(), "{}", o.stdout);
        assert_preview(&o.json);
        if i > 0 {
            ik.push(o.ms);
        }
    }
    rows.push((
        "inkscape round (1 op + 512px preview)".into(),
        median(&mut ik.clone()),
        200,
    ));

    eprintln!(
        "\n{:<40} {:>10} {:>10}   all samples (ms)",
        "operation (CLI wall time)", "median ms", "bound ms"
    );
    for (name, med, bound) in &rows {
        let samples = match name.as_str() {
            n if n.starts_with("session.new gimp") => &gimp_new,
            n if n.starts_with("session.new ink") => &ink_new,
            n if n.starts_with("gimp round") => &g,
            _ => &ik,
        };
        eprintln!("{name:<40} {med:>10} {bound:>10}   {samples:?}");
    }
    let failures: Vec<_> = rows.iter().filter(|(_, m, b)| m > b).collect();
    assert!(failures.is_empty(), "latency over bound: {failures:?}");
}

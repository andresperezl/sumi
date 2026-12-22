//! Animated GIF export through real GIMP: frames as shown, size, repeats.

use serde_json::json;
use sumi_e2e::*;

/// 8 frames of a 20 px square moving over `ground`; every second one is a group, so both frame paths run.
fn frames(env: &Env, s: &str, ground: &str) {
    env.ok(
        s,
        "session.new",
        json!({"backend": "gimp", "width": 200, "height": 120, "background": "transparent", "reproducible": true}),
    );
    let o = env.script(
        s,
        &format!(
            "for (let i = 0; i < 8; i++) {{
               const parent = i % 2 ? `g${{i}}` : undefined, name = `f${{i}}`;
               if (parent) gimp.layer.new_group({{name: parent}});
               gimp.layer.new({{name, parent, fill: 'transparent'}});
               {ground}
               gimp.select.rect({{x: 10 + 20 * i, y: 40, width: 20, height: 20}});
               gimp.draw.fill({{layer: name, color: '#e04020'}});
               gimp.select.set({{action: 'none'}});
             }}
             gimp.layer.delete({{layer: 'Background'}});"
        ),
        None,
    );
    assert!(o.ok(), "{}\n{}", o.stdout, o.stderr);
}

fn export(env: &Env, s: &str, name: &str, extra: serde_json::Value) -> std::path::PathBuf {
    let path = env.path(name);
    let mut p = json!({"path": path, "overwrite": true});
    p.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let r = env.ok(s, "doc.export", p);
    assert_eq!(r["bytes"], std::fs::metadata(&path).unwrap().len());
    path
}

#[test]
#[cfg_attr(
    not(sumi_hosts),
    ignore = "needs SUMI_E2E=1 or SUMI_HOST_TESTS=1: starts GIMP and Inkscape"
)]
fn animated_gif_frames_are_exact_small_and_repeatable() {
    require_e2e!();
    let env = Env::new();

    // Transparent ground: the square must vanish from where it was.
    frames(&env, "a", "");
    let gif = export(&env, "a", "a.gif", json!({"animate": true, "delay_ms": 70}));
    magick(
        &[
            gif.to_str().unwrap(),
            "-coalesce",
            "-background",
            "#00ff00",
            "-alpha",
            "remove",
        ],
        &env.path("shown_%d.png"),
    );
    for i in 0..8 {
        let layer = if i % 2 == 1 { "g" } else { "f" };
        let source = export(
            &env,
            "a",
            "layer.png",
            json!({"layer": format!("{layer}{i}")}),
        );
        magick(
            &[
                source.to_str().unwrap(),
                "-background",
                "#00ff00",
                "-alpha",
                "remove",
            ],
            &env.path("want.png"),
        );
        let c = compare(&env.path(&format!("shown_{i}.png")), &env.path("want.png"));
        assert_eq!(c.rmse, 0.0, "frame {i}");
    }

    let ground = "gimp.draw.gradient({layer: name, start: [0, 0], end: [200, 120], colors: ['#203060', '#e0c090']});";
    frames(&env, "b", ground);
    let moving = export(&env, "b", "b.gif", json!({"animate": true}));
    let still = export(&env, "b", "still.gif", json!({"layer": "f0"}));
    let size = |p: &std::path::Path| std::fs::metadata(p).unwrap().len();
    assert!(
        size(&moving) < 2 * size(&still),
        "8 frames: {} bytes, one: {}",
        size(&moving),
        size(&still)
    );

    frames(&env, "c", ground);
    let again = export(&env, "c", "c.gif", json!({"animate": true}));
    assert_eq!(
        std::fs::read(again).unwrap(),
        std::fs::read(moving).unwrap()
    );
}

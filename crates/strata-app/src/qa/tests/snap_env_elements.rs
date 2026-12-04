// SPDX-License-Identifier: MIT

use serde_json::json;
use strata_qa::Remembered;

use super::{Rune, all_pass, launched, passes, staged_after, write_settings};
use crate::shell;

fn test_snap_env(b: Rune) {
    let _folder = launched(&b);
    let kept = Remembered::default();
    let dir = tempfile::tempdir().unwrap();

    // Elements query & pointer tracking.
    let init = passes(&b, &kept, &json!({ "query": "elements" }));
    assert_eq!(
        (&init["viewport"], &init["scale"]),
        (&json!([1200.0, 760.0]), &json!(1.0))
    );
    assert!(
        init["elements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["text"].as_str() == Some("readme.md"))
    );
    passes(&b, &kept, &json!({ "move": { "entry": "readme.md" } }));
    let moved = passes(&b, &kept, &json!({ "query": "elements" }));
    assert!(moved["pointer"]["at"].is_array() && moved["pointer"]["cursor"].is_string());

    // Snap 2x writes valid PNG and restores runtime scale.
    let shot = dir.path().join("nested/shot-2x.png");
    let r = passes(
        &b,
        &kept,
        &json!({ "snap": { "path": shot, "scale": 2.0 } }),
    );
    assert_eq!((&r["width"], &r["height"]), (&json!(2400), &json!(1520)));
    assert!(
        std::fs::read(&shot)
            .unwrap()
            .starts_with(b"\x89PNG\r\n\x1a\n")
    );
    assert_eq!(
        passes(&b, &kept, &json!({ "query": "elements" }))["scale"],
        json!(1.0)
    );

    // Env overrides theme, scale, resize, and reduce_motion; async GLib keeps virtual clock fixed; step_ms advances it.
    let dark_bg = b.app_read(|a| a.look.kit.c.bg_base);
    assert_eq!(
        passes(&b, &kept, &json!({ "env": { "theme": "light" } }))["dark_system"],
        json!(false)
    );
    assert_ne!(b.app_read(|a| a.look.kit.c.bg_base), dark_bg);
    assert!(!b.app_read(|a| {
        shell::themes(a)
            .resolved_theme(shell::preferences(a))
            .dark_background()
    }));
    passes(
        &b,
        &kept,
        &json!({ "env": { "theme": "dark", "scale": 2.0 } }),
    );
    passes(&b, &kept, &json!({ "resize": { "width": 1100 } }));
    let resized = passes(&b, &kept, &json!({ "query": "elements" }));
    assert_eq!(
        (&resized["scale"], &resized["viewport"][0]),
        (&json!(2.0), &json!(1100.0))
    );

    let anim = passes(&b, &kept, &json!({ "env": { "animations": true } }));
    assert_eq!(
        (&anim["animations"], &anim["reduced_motion"]),
        (&json!(true), &json!(false))
    );

    let t = || {
        passes(&b, &kept, &json!({ "query": "elements" }))["t"]
            .as_f64()
            .unwrap()
    };
    let t0 = t();
    all_pass(
        &b,
        &kept,
        &[
            json!({ "select": { "entry": "documents" } }),
            json!({ "wait": { "entry": "notes.txt", "dir": "documents" } }),
            json!({ "sleep": 20 }),
        ],
    );
    let t1 = t();
    assert!((t1 - t0).abs() < 0.001);
    let t2 = passes(&b, &kept, &json!({ "step_ms": { "ms": 120, "frames": 6 } }))["t"]
        .as_f64()
        .unwrap();
    assert!((t2 - t1 - 0.12).abs() < 0.005);
}

#[test]
fn elements_env_snap_and_virtual_clock() {
    staged_after(
        "snap_env_elements::elements_env_snap_and_virtual_clock",
        None,
        || write_settings("mode = \"theme\"\ntheme = \"azure-glow\"\nreduce_motion = true\n"),
        test_snap_env,
    );
}

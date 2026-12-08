// SPDX-License-Identifier: MIT

use std::path::PathBuf;

use crate::manifest::{PluginManifest, PluginSource};

use super::{PluginDescriptor, PluginHealth, PluginMetrics};

#[test]
fn plugin_descriptor_roundtrips_json_across_health_states() {
    let manifest = PluginManifest::from_toml_str(
        r#"
        id = "acme.inspector"
        name = "Inspector"
        version = "0.1.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
    )
    .expect("manifest");

    for health in [
        PluginHealth::Active,
        PluginHealth::Disabled,
        PluginHealth::Error {
            message: "boom".into(),
            traceback: "stack traceback:\n  init.luau:4".into(),
        },
    ] {
        let desc = PluginDescriptor {
            manifest: manifest.clone(),
            source: PluginSource::User,
            dir: PathBuf::from("/tmp/plugins/acme.inspector"),
            health,
            metrics: PluginMetrics {
                opens: 3,
                renders: 7,
                actions: 2,
                annotations: 4,
                sidebar_refreshes: 5,
                reloads: 1,
                errors: 0,
                last_open_us: 1200,
                last_render_us: 450,
                last_annotate_us: 800,
                last_sidebar_us: 950,
            },
            settings: serde_json::Map::from_iter([("hex".into(), serde_json::json!(true))]),
            enabled: true,
            override_builtin: false,
        };
        let encoded = serde_json::to_string(&desc).expect("serialize descriptor");
        let decoded: PluginDescriptor =
            serde_json::from_str(&encoded).expect("deserialize descriptor");
        assert_eq!(decoded, desc);
    }
}

#[test]
fn plugin_metrics_merge_from_accumulates_sidebar_counters() {
    let mut base = PluginMetrics {
        opens: 1,
        annotations: 2,
        sidebar_refreshes: 3,
        last_sidebar_us: 400,
        ..PluginMetrics::default()
    };
    let sibling = PluginMetrics {
        actions: 4,
        sidebar_refreshes: 7,
        errors: 1,
        last_sidebar_us: 1200,
        ..PluginMetrics::default()
    };
    base.merge_from(&sibling);
    assert_eq!(base.opens, 1);
    assert_eq!(base.actions, 4);
    assert_eq!(base.annotations, 2);
    assert_eq!(base.sidebar_refreshes, 10);
    assert_eq!(base.errors, 1);
    assert_eq!(base.last_sidebar_us, 1200);
}

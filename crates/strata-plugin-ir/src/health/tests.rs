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
                reloads: 1,
                errors: 0,
                last_open_us: 1200,
                last_render_us: 450,
                last_annotate_us: 800,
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

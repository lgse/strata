// SPDX-License-Identifier: MIT

use super::{
    CURRENT_PLUGIN_API_VERSION, Capability, EnumOption, MAX_SCHEMA_DEPTH,
    MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestError, PluginKind, PluginManifest, PreviewMatcher,
    SettingFieldKind, SettingFieldSchema,
};

const VALID_MANIFEST: &str = r#"
id = "acme.font-preview"
name = "Font Specimen Preview"
version = "1.0.0"
api_version = 1
description = "Renders specimen pangrams"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["clipboard"]

[preview]
extensions = ["ttf", "otf", "tar.gz"]
mime_types = ["font/*", "application/font-woff"]
filename_globs = ["Makefile", "*.spec.?"]
priority = 10
override_builtin = false

[defaults]
sample_text = "The quick brown fox"
font_size = 24
show_metrics = true
layout = "specimen"

[[settings_schema]]
key = "sample_text"
label = "Sample text"
section = "Display"
type = "string"
placeholder = "Enter text"

[[settings_schema]]
key = "font_size"
label = "Font size"
section = "Display"
type = "int"
min = 12
max = 72
step = 2
unit = "pt"

[[settings_schema]]
key = "scale"
label = "Scale"
type = "float"
min = 0.5
max = 4.0
step = 0.25

[[settings_schema]]
key = "show_metrics"
label = "Show metrics"
type = "bool"

[[settings_schema]]
key = "layout"
label = "Layout"
type = "enum"
options = [
  { value = "specimen", label = "Specimen" },
  { value = "waterfall", label = "Waterfall", description = "Multiple sizes" },
]

[[settings_schema]]
key = "tags"
label = "Tags"
type = "string_list"

[[settings_schema]]
key = "presets"
label = "Presets"
type = "object_list"
item_fields = [
  { key = "title", label = "Title", type = "string" },
  { key = "size", label = "Size", type = "int", min = 8, max = 96 },
]
"#;

#[test]
fn parses_valid_manifest_and_roundtrips_json() {
    let manifest = PluginManifest::from_toml_str(VALID_MANIFEST).expect("valid manifest");
    assert_eq!(manifest.id, "acme.font-preview");
    assert_eq!(manifest.api_version, CURRENT_PLUGIN_API_VERSION);
    assert!(manifest.has_kind(PluginKind::Preview));
    assert!(manifest.has_capability(Capability::Clipboard));
    assert!(!manifest.has_capability(Capability::Process));
    assert_eq!(manifest.settings_schema.len(), 7);

    let json = serde_json::to_string(&manifest).expect("serialize json");
    let decoded: PluginManifest = serde_json::from_str(&json).expect("deserialize json");
    assert_eq!(decoded, manifest);
}

#[test]
fn reports_parse_error_on_malformed_toml() {
    let err = PluginManifest::from_toml_str("id = [unclosed").expect_err("malformed toml");
    assert!(matches!(err, ManifestError::Parse { .. }));
}

#[test]
fn preview_matcher_handles_extensions_mimes_and_globs() {
    let matcher = PreviewMatcher {
        extensions: vec!["TTF".into(), ".otf".into(), "tar.gz".into()],
        mime_types: vec!["font/*".into(), "application/x-pkcs12".into()],
        filename_globs: vec!["Makefile".into(), "cert-*.pem".into(), "img_??.raw".into()],
        priority: 5,
        override_builtin: false,
    };

    // Case-insensitive extension matching (single & compound)
    assert!(matcher.matches("Inter-Regular.ttf", "application/octet-stream"));
    assert!(matcher.matches("Inter-Regular.OTF", "application/octet-stream"));
    assert!(matcher.matches("archive.TAR.GZ", "application/octet-stream"));
    assert!(!matcher.matches(".ttf", "application/octet-stream"));
    assert!(!matcher.matches("tar.gz", "application/octet-stream"));

    // MIME exact & wildcard matching
    assert!(matcher.matches("unknown", "font/woff2"));
    assert!(matcher.matches("unknown", "FONT/SFNT"));
    assert!(matcher.matches("unknown", "application/x-pkcs12"));
    assert!(!matcher.matches("unknown", "image/png"));
    assert!(!matcher.matches("unknown", "fonts/ttf"));

    // Filename glob matching (* and ?)
    assert!(matcher.matches("Makefile", "text/plain"));
    assert!(matcher.matches("cert-prod-2026.pem", "application/octet-stream"));
    assert!(matcher.matches("img_01.raw", "application/octet-stream"));
    assert!(!matcher.matches("img_001.raw", "application/octet-stream"));
    assert!(!matcher.matches("makefile", "text/plain"));
}

#[test]
fn rejects_missing_or_unsupported_api_version() {
    let missing = PluginManifest::from_toml_str(
        r#"
        id = "acme.missing-api"
        name = "Missing API"
        version = "1.0.0"
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
    )
    .expect_err("missing api_version must be rejected");
    assert!(
        matches!(missing, ManifestError::Parse { ref message } if message.contains("api_version")),
        "expected parse error mentioning api_version, got: {missing}"
    );

    for bad_version in [0, CURRENT_PLUGIN_API_VERSION + 1] {
        let src = format!(
            r#"
            id = "acme.bad-api"
            name = "Bad API"
            version = "1.0.0"
            api_version = {bad_version}
            kinds = ["preview"]
            [preview]
            extensions = ["bin"]
            "#
        );
        let err = PluginManifest::from_toml_str(&src)
            .expect_err(&format!("api_version = {bad_version} must be rejected"));
        let expected_range =
            format!("{MIN_SUPPORTED_PLUGIN_API_VERSION}..={CURRENT_PLUGIN_API_VERSION}");
        assert!(
            matches!(
                err,
                ManifestError::Validation { ref message, .. }
                    if message.contains(&format!("manifest 'api_version' {bad_version} is not supported"))
                        && message.contains(&expected_range)
            ),
            "unexpected validation error for api_version = {bad_version}: {err}"
        );
    }

    let ok = PluginManifest::from_toml_str(&format!(
        r#"
        id = "acme.good-api"
        name = "Good API"
        version = "1.0.0"
        api_version = {CURRENT_PLUGIN_API_VERSION}
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#
    ))
    .expect("supported api_version must pass validation");
    assert_eq!(ok.api_version, CURRENT_PLUGIN_API_VERSION);
}

#[test]
fn rejects_invalid_manifest_identities_paths_and_matchers() {
    let cases = [
        (
            "empty id",
            "id = \"\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = [\"preview\"]\n[preview]\nextensions = [\"a\"]",
        ),
        (
            "bad id chars",
            "id = \"bad id/x\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = [\"preview\"]\n[preview]\nextensions = [\"a\"]",
        ),
        (
            "dotdot id",
            "id = \"..\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = [\"preview\"]\n[preview]\nextensions = [\"a\"]",
        ),
        (
            "absolute entry",
            "id = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nentry = \"/etc/passwd\"\nkinds = [\"preview\"]\n[preview]\nextensions = [\"a\"]",
        ),
        (
            "parent traversal entry",
            "id = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nentry = \"../escape.luau\"\nkinds = [\"preview\"]\n[preview]\nextensions = [\"a\"]",
        ),
        (
            "missing preview table",
            "id = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = [\"preview\"]",
        ),
        (
            "empty preview matchers",
            "id = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = [\"preview\"]\n[preview]",
        ),
        (
            "empty kinds",
            "id = \"a.b\"\nname = \"A\"\nversion = \"1\"\napi_version = 1\nkinds = []",
        ),
    ];

    for (label, toml_src) in cases {
        let err = PluginManifest::from_toml_str(toml_src)
            .expect_err(&format!("case '{label}' should be rejected"));
        assert!(
            matches!(
                err,
                ManifestError::Validation { .. } | ManifestError::Parse { .. }
            ),
            "unexpected error for '{label}': {err}"
        );
    }
}

#[test]
fn rejects_invalid_settings_schema_bounds_duplicates_and_depth() {
    let base = PluginManifest::from_toml_str(
        r#"
        id = "acme.test"
        name = "Test"
        version = "1.0.0"
        api_version = 1
        kinds = ["preview"]
        [preview]
        extensions = ["bin"]
        "#,
    )
    .expect("base");

    // Duplicate keys
    let mut dup = base.clone();
    dup.settings_schema = vec![
        SettingFieldSchema {
            key: "a".into(),
            label: "A".into(),
            description: None,
            section: None,
            kind: SettingFieldKind::Bool,
        },
        SettingFieldSchema {
            key: "a".into(),
            label: "A2".into(),
            description: None,
            section: None,
            kind: SettingFieldKind::Bool,
        },
    ];
    assert!(matches!(
        dup.validate(),
        Err(ManifestError::Validation { .. })
    ));

    // Inverted int bounds
    let mut bad_int = base.clone();
    bad_int.settings_schema = vec![SettingFieldSchema {
        key: "n".into(),
        label: "N".into(),
        description: None,
        section: None,
        kind: SettingFieldKind::Int {
            min: Some(10),
            max: Some(5),
            step: None,
            unit: None,
        },
    }];
    assert!(matches!(
        bad_int.validate(),
        Err(ManifestError::Validation { .. })
    ));

    // Non-finite float bound
    let mut bad_float = base.clone();
    bad_float.settings_schema = vec![SettingFieldSchema {
        key: "f".into(),
        label: "F".into(),
        description: None,
        section: None,
        kind: SettingFieldKind::Float {
            min: Some(f64::NAN),
            max: Some(1.0),
            step: None,
            unit: None,
        },
    }];
    assert!(matches!(
        bad_float.validate(),
        Err(ManifestError::Validation { .. })
    ));

    // Duplicate enum option values
    let mut bad_enum = base.clone();
    bad_enum.settings_schema = vec![SettingFieldSchema {
        key: "e".into(),
        label: "E".into(),
        description: None,
        section: None,
        kind: SettingFieldKind::Enum {
            options: vec![
                EnumOption {
                    value: "x".into(),
                    label: "X1".into(),
                    description: None,
                },
                EnumOption {
                    value: "x".into(),
                    label: "X2".into(),
                    description: None,
                },
            ],
        },
    }];
    assert!(matches!(
        bad_enum.validate(),
        Err(ManifestError::Validation { .. })
    ));

    // Excessive object_list recursion depth
    let mut nested = SettingFieldSchema {
        key: "leaf".into(),
        label: "Leaf".into(),
        description: None,
        section: None,
        kind: SettingFieldKind::Bool,
    };
    for level in 0..=MAX_SCHEMA_DEPTH {
        nested = SettingFieldSchema {
            key: format!("lvl_{level}"),
            label: format!("Level {level}"),
            description: None,
            section: None,
            kind: SettingFieldKind::ObjectList {
                item_fields: vec![nested],
            },
        };
    }
    let mut too_deep = base;
    too_deep.settings_schema = vec![nested];
    assert!(matches!(
        too_deep.validate(),
        Err(ManifestError::Validation { .. })
    ));
}

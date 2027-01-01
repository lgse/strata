// SPDX-License-Identifier: MIT

use super::{
    CURRENT_PLUGIN_API_VERSION, Capability, EnumOption, MAX_MANIFEST_BYTES,
    MAX_PREVIEW_MATCHER_ENTRIES, MAX_PREVIEW_MATCHER_ENTRY_BYTES, MAX_SCHEMA_DEPTH,
    MIN_SUPPORTED_PLUGIN_API_VERSION, ManifestError, PluginKind, PluginManifest, PreviewMatcher,
    ProcessScope, SettingFieldKind, SettingFieldSchema, validate_unix_http_socket_path,
};
use crate::listing::{PluginCategory, shown_topics};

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
    assert_eq!(manifest.api_version, MIN_SUPPORTED_PLUGIN_API_VERSION);
    assert!(!manifest.default_enabled);
    assert!(manifest.has_kind(PluginKind::Preview));
    assert!(manifest.has_capability(Capability::Clipboard));
    assert!(!manifest.has_capability(Capability::Process));
    assert_eq!(manifest.settings_schema.len(), 7);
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

    assert!(matcher.matches("Inter-Regular.ttf", "application/octet-stream"));
    assert!(matcher.matches("Inter-Regular.OTF", "application/octet-stream"));
    assert!(matcher.matches("archive.TAR.GZ", "application/octet-stream"));
    assert!(!matcher.matches(".ttf", "application/octet-stream"));
    assert!(!matcher.matches("tar.gz", "application/octet-stream"));

    assert!(matcher.matches("unknown", "font/woff2"));
    assert!(matcher.matches("unknown", "FONT/SFNT"));
    assert!(matcher.matches("unknown", "application/x-pkcs12"));
    assert!(!matcher.matches("unknown", "image/png"));
    assert!(!matcher.matches("unknown", "fonts/ttf"));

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

#[test]
fn color_schema_parses_and_validates_default_hex_values() {
    let valid_toml = r##"
id = "acme.colors"
name = "Colors"
version = "1.0.0"
api_version = 2
kinds = ["annotations"]

[defaults]
primary = ""
accent = "#FF8800"
translucent = "#11223380"

[[settings_schema]]
key = "primary"
label = "Primary color"
type = "color"
default_tone = "warning"

[[settings_schema]]
key = "accent"
label = "Accent color"
type = "color"

[[settings_schema]]
key = "translucent"
label = "Translucent color"
type = "color"
alpha = true
"##;
    let parsed = PluginManifest::from_toml_str(valid_toml).expect("valid color schema");
    assert_eq!(
        parsed.settings_schema[0].kind,
        SettingFieldKind::Color {
            alpha: false,
            default_tone: Some(crate::AnnotationTone::Warning),
        }
    );
    assert_eq!(
        parsed.settings_schema[2].kind,
        SettingFieldKind::Color {
            alpha: true,
            default_tone: None,
        }
    );

    let bad_hex = valid_toml.replace("#FF8800", "not-a-color");
    assert!(matches!(
        PluginManifest::from_toml_str(&bad_hex),
        Err(ManifestError::Validation { .. })
    ));

    let bad_alpha = valid_toml.replace("#FF8800", "#FF880080");
    assert!(matches!(
        PluginManifest::from_toml_str(&bad_alpha),
        Err(ManifestError::Validation { .. })
    ));
}

#[test]
fn parses_annotations_manifest_with_columns_and_process_policy() {
    let src = r#"
id = "strata.git-status"
name = "Git Status"
version = "1.0.0"
api_version = 2
default_enabled = true
description = "Shows Git branch and status badges."
entry = "init.luau"
kinds = ["annotations"]
capabilities = ["process"]

[annotations]
priority = 100
ancestor_markers = [".git"]
child_markers = [".git"]
exclude_paths_setting = "exclude_paths"
watch_root_paths = [".git/HEAD", ".git/index", ".git/refs/heads"]

[[annotations.columns]]
id = "status"
title = "Git status"
width = 110
min_width = 72
align = "start"
sortable = true
default_sort_dir = "desc"
default_sort_rank = 20
auto_show = true
default_after = "name"

[process]
scope = "ancestor_root"
allowed_programs = ["git"]

[[settings_schema]]
key = "exclude_paths"
label = "Exclude paths"
type = "string_list"
"#;

    let manifest = PluginManifest::from_toml_str(src).expect("valid annotations manifest");
    assert_eq!(manifest.api_version, 2);
    assert!(manifest.default_enabled);
    assert!(manifest.has_kind(PluginKind::Annotations));

    let ann = manifest.annotations.as_ref().expect("annotations table");
    let col = &ann.columns[0];
    assert_eq!(col.effective_default_after(), "name");

    let proc_policy = manifest.process.as_ref().expect("process table");
    assert_eq!(proc_policy.scope, ProcessScope::AncestorRoot);
    assert_eq!(proc_policy.allowed_programs, vec!["git"]);

    let alias_src = r#"
id = "acme.dual"
name = "Dual"
version = "1.0.0"
api_version = 2
kinds = ["Preview", "Annotations"]
[preview]
extensions = ["txt"]
[annotations]
[[annotations.columns]]
id = "tag_1"
title = "Tag"
"#;
    let dual = PluginManifest::from_toml_str(alias_src).expect("dual-kind manifest");
    assert!(dual.has_kind(PluginKind::Preview));
    assert!(dual.has_kind(PluginKind::Annotations));
    let default_col = &dual.annotations.as_ref().expect("ann").columns[0];
    assert_eq!(default_col.effective_default_after(), "name");
}

#[test]
fn rejects_invalid_annotations_and_process_manifests() {
    let cases = [
        (
            "annotations with api_version 1",
            r#"
            id = "a.v1"
            name = "V1"
            version = "1.0.0"
            api_version = 1
            kinds = ["annotations"]
            "#,
        ),
        (
            "ancestor_markers traversal",
            r#"
            id = "a.m"
            name = "M"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            ancestor_markers = ["../.git"]
            "#,
        ),
        (
            "ancestor_markers absolute",
            r#"
            id = "a.m"
            name = "M"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            ancestor_markers = ["/.git"]
            "#,
        ),
        (
            "child_markers with slash",
            r#"
            id = "a.m"
            name = "M"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            child_markers = ["a/b"]
            "#,
        ),
        (
            "watch_root_paths traversal",
            r#"
            id = "a.w"
            name = "W"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            watch_root_paths = [".git/../HEAD"]
            "#,
        ),
        (
            "exclude_paths_setting missing from schema",
            r#"
            id = "a.e"
            name = "E"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            exclude_paths_setting = "missing_key"
            "#,
        ),
        (
            "exclude_paths_setting wrong schema type",
            r#"
            id = "a.e"
            name = "E"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            exclude_paths_setting = "flag"
            [[settings_schema]]
            key = "flag"
            label = "Flag"
            type = "bool"
            "#,
        ),
        (
            "too many columns",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [
                { id = "c1", title = "1" },
                { id = "c2", title = "2" },
                { id = "c3", title = "3" },
                { id = "c4", title = "4" },
                { id = "c5", title = "5" },
            ]
            "#,
        ),
        (
            "duplicate column id",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [
                { id = "dup", title = "One" },
                { id = "dup", title = "Two" },
            ]
            "#,
        ),
        (
            "uppercase column id",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [{ id = "Status", title = "Status" }]
            "#,
        ),
        (
            "width out of range",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [{ id = "c1", title = "One", width = 30 }]
            "#,
        ),
        (
            "min_width exceeds width",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [{ id = "c1", title = "One", width = 80, min_width = 90 }]
            "#,
        ),
        (
            "non-finite default_sort_rank",
            r#"
            id = "a.c"
            name = "C"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [annotations]
            columns = [{ id = "c1", title = "One", default_sort_rank = nan }]
            "#,
        ),
        (
            "process section without process capability",
            r#"
            id = "a.p"
            name = "P"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            [process]
            scope = "directory"
            "#,
        ),
        (
            "ancestor_root scope without ancestor_markers",
            r#"
            id = "a.p"
            name = "P"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            capabilities = ["process"]
            [process]
            scope = "ancestor_root"
            allowed_programs = ["git"]
            "#,
        ),
        (
            "process capability without a [process] table",
            r#"
            id = "a.p"
            name = "P"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            capabilities = ["process"]
            "#,
        ),
        (
            "empty allowed_programs",
            r#"
            id = "a.p"
            name = "P"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            capabilities = ["process"]
            [process]
            scope = "directory"
            allowed_programs = []
            "#,
        ),
        (
            "allowed_programs path separator rejected",
            r#"
            id = "a.p"
            name = "P"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            capabilities = ["process"]
            [process]
            scope = "directory"
            allowed_programs = ["/usr/bin/git"]
            "#,
        ),
    ];

    for (label, src) in cases {
        let err = PluginManifest::from_toml_str(src)
            .expect_err(&format!("case '{label}' must be rejected"));
        assert!(
            matches!(err, ManifestError::Validation { .. }),
            "expected validation error for '{label}', got: {err}"
        );
    }
}

#[test]
fn parses_valid_v3_sidebar_and_unix_http_manifest_with_aliases() {
    let manifest = PluginManifest::from_toml_str(
        r#"
        id = "strata.tailscale-sftp"
        name = "Tailscale"
        version = "1.0.0"
        api_version = 3
        kinds = ["Sidebar"]
        capabilities = ["UnixHttp", "clipboard"]

        [sidebar]
        priority = 50
        refresh_interval_ms = 30000

        [[sidebar.sections]]
        id = "tailscale"
        title = "TAILSCALE"

        [unix_http]
        allowed_sockets = [
            "/run/tailscale/tailscaled.sock",
            "/var/run/tailscale/tailscaled.sock",
        ]
        allowed_paths = ["/localapi/v0/status"]
        "#,
    )
    .expect("valid v3 sidebar manifest");

    assert_eq!(manifest.api_version, 3);
    assert!(manifest.has_kind(PluginKind::Sidebar));
    assert!(manifest.has_capability(Capability::UnixHttp));

    let sidebar = manifest.sidebar.as_ref().expect("sidebar manifest");
    assert!(!sidebar.sections[0].default_collapsed);
    assert!(sidebar.sections[0].hide_when_empty);
}

#[test]
fn rejects_invalid_v3_sidebar_and_unix_http_manifests() {
    let cases = [
        (
            "sidebar kind requires api_version >= 3",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 2
            kinds = ["sidebar"]
            [sidebar]
            [[sidebar.sections]]
            id = "main"
            title = "MAIN"
            "#,
        ),
        (
            "sidebar kind without [sidebar] table",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            "#,
        ),
        (
            "[sidebar] table without sidebar kind",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            [sidebar]
            [[sidebar.sections]]
            id = "main"
            title = "MAIN"
            "#,
        ),
        (
            "sidebar empty sections",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            sections = []
            "#,
        ),
        (
            "sidebar too many sections",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            sections = [
                { id = "s1", title = "1" },
                { id = "s2", title = "2" },
                { id = "s3", title = "3" },
                { id = "s4", title = "4" },
                { id = "s5", title = "5" },
            ]
            "#,
        ),
        (
            "sidebar duplicate section id",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            sections = [
                { id = "dup", title = "One" },
                { id = "dup", title = "Two" },
            ]
            "#,
        ),
        (
            "sidebar invalid section id chars",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            sections = [{ id = "bad:id", title = "One" }]
            "#,
        ),
        (
            "sidebar section title control char",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            sections = [{ id = "sec", title = "Line1\nLine2" }]
            "#,
        ),
        (
            "sidebar refresh_interval_ms below minimum",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            refresh_interval_ms = 4999
            sections = [{ id = "sec", title = "One" }]
            "#,
        ),
        (
            "sidebar refresh_interval_ms above maximum",
            r#"
            id = "a.s"
            name = "S"
            version = "1.0.0"
            api_version = 3
            kinds = ["sidebar"]
            [sidebar]
            refresh_interval_ms = 3600001
            sections = [{ id = "sec", title = "One" }]
            "#,
        ),
        (
            "unix_http capability requires api_version >= 3",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 2
            kinds = ["annotations"]
            capabilities = ["unix_http"]
            [unix_http]
            allowed_sockets = ["/run/demo/daemon.sock"]
            allowed_paths = ["/status"]
            "#,
        ),
        (
            "unix_http capability without [unix_http] table",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            capabilities = ["unix_http"]
            "#,
        ),
        (
            "[unix_http] table without unix_http capability",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            [unix_http]
            allowed_sockets = ["/run/demo/daemon.sock"]
            allowed_paths = ["/status"]
            "#,
        ),
        (
            "unix_http empty allowed_sockets",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            capabilities = ["unix_http"]
            [unix_http]
            allowed_sockets = []
            allowed_paths = ["/status"]
            "#,
        ),
        (
            "unix_http sensitive session bus socket rejected",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            capabilities = ["unix_http"]
            [unix_http]
            allowed_sockets = ["/run/user/1000/bus"]
            allowed_paths = ["/status"]
            "#,
        ),
        (
            "unix_http path with query rejected",
            r#"
            id = "a.u"
            name = "U"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            capabilities = ["unix_http"]
            [unix_http]
            allowed_sockets = ["/run/demo/daemon.sock"]
            allowed_paths = ["/status?full=1"]
            "#,
        ),
    ];

    for (label, src) in cases {
        let err = PluginManifest::from_toml_str(src)
            .expect_err(&format!("case '{label}' must be rejected"));
        assert!(
            matches!(err, ManifestError::Validation { .. }),
            "expected validation error for '{label}', got: {err}"
        );
    }
}

#[test]
fn parses_valid_v4_search_manifest_with_unix_http() {
    let manifest = PluginManifest::from_toml_str(
        r#"
        id = "acme.search"
        name = "Search"
        version = "1.0.0"
        api_version = 4
        kinds = ["Search"]
        capabilities = ["unix_http"]

        [search]
        label = "Acme Search"

        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/v0/search"]
        "#,
    )
    .expect("valid v4 search manifest");

    assert_eq!(manifest.api_version, 4);
    assert!(manifest.has_kind(PluginKind::Search));
    assert!(manifest.has_capability(Capability::UnixHttp));
    assert_eq!(
        manifest.search.as_ref().expect("search manifest").label,
        "Acme Search"
    );
}

#[test]
fn rejects_invalid_v4_search_manifests() {
    let too_long_label = "a".repeat(crate::MAX_SEARCH_LABEL_BYTES + 1);
    let cases = [
        (
            "search kind without [search] table",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 4
            kinds = ["search"]
            "#
            .to_owned(),
        ),
        (
            "[search] table without search kind",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 3
            kinds = ["annotations"]
            [search]
            label = "Acme Search"
            "#
            .to_owned(),
        ),
        (
            "search empty label",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 4
            kinds = ["search"]
            [search]
            label = "   "
            "#
            .to_owned(),
        ),
        (
            "search label too long",
            format!(
                r#"
                id = "a.search"
                name = "Search"
                version = "1.0.0"
                api_version = 4
                kinds = ["search"]
                [search]
                label = "{too_long_label}"
                "#
            ),
        ),
        (
            "search label control char",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 4
            kinds = ["search"]
            [search]
            label = "Line1\nLine2"
            "#
            .to_owned(),
        ),
        (
            "search label bidi override",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 4
            kinds = ["search"]
            [search]
            label = "Docs\u202Etxt.exe"
            "#
            .to_owned(),
        ),
        (
            "search label bidi isolate",
            r#"
            id = "a.search"
            name = "Search"
            version = "1.0.0"
            api_version = 4
            kinds = ["search"]
            [search]
            label = "\u2067Docs"
            "#
            .to_owned(),
        ),
    ];

    for (label, src) in cases {
        let err = PluginManifest::from_toml_str(&src)
            .expect_err(&format!("case '{label}' must be rejected"));
        assert!(
            matches!(err, ManifestError::Validation { .. }),
            "expected validation error for '{label}', got: {err}"
        );
    }

    let err = PluginManifest::from_toml_str(
        r#"
        id = "a.search"
        name = "Search"
        version = "1.0.0"
        api_version = 3
        kinds = ["search"]
        [search]
        label = "Acme Search"
        "#,
    )
    .expect_err("api_version 3 search kind must be rejected");
    assert!(
        matches!(
            err,
            ManifestError::Validation { ref message, .. }
                if message.contains("search plugins require api_version >= 4")
        ),
        "unexpected error for v3 search manifest: {err}"
    );
}

#[test]
fn misspelt_keys_are_errors_not_silent_defaults() {
    let cases = [
        (
            "top-level key",
            "id = \"a.p\"\nname = \"P\"\nversion = \"1.0.0\"\napi_version = 2\ncapabilites = [\"process\"]\n",
        ),
        (
            "[process] key",
            "id = \"a.p\"\nname = \"P\"\nversion = \"1.0.0\"\napi_version = 2\nkinds = [\"annotations\"]\ncapabilities = [\"process\"]\n[process]\nallowed_program = [\"git\"]\n",
        ),
        (
            "[unix_http] key",
            "id = \"a.u\"\nname = \"U\"\nversion = \"1.0.0\"\napi_version = 3\nkinds = [\"sidebar\"]\ncapabilities = [\"unix_http\"]\n[unix_http]\nallowed_socket = [\"/run/demo/daemon.sock\"]\nallowed_paths = [\"/status\"]\n",
        ),
    ];
    for (label, src) in cases {
        let err = PluginManifest::from_toml_str(src)
            .expect_err(&format!("a misspelt {label} must be rejected"));
        assert!(
            matches!(err, ManifestError::Parse { .. }),
            "expected a parse error for a misspelt {label}, got: {err}"
        );
    }
}

#[test]
fn sockets_of_privileged_daemons_are_refused_and_ordinary_ones_accepted() {
    for refused in [
        "/run/docker.sock",
        "/var/run/docker.sock",
        "/run/user/1000/podman/podman.sock",
        "/run/containerd/containerd.sock",
        "/run/libvirt/libvirt-sock",
        "/var/lib/incus/unix.socket",
        "/run/dbus/system_bus_socket",
        "/run/systemd/private",
        "/tmp/ssh-AbCdEf/agent.4242",
        "/tmp/.X11-unix/X0",
    ] {
        assert!(
            validate_unix_http_socket_path(refused).is_err(),
            "{refused} must be refused"
        );
    }
    for accepted in ["/run/tailscale/tailscaled.sock", "/run/demo/daemon.sock"] {
        assert_eq!(validate_unix_http_socket_path(accepted), Ok(()));
    }
}

#[test]
fn a_manifest_that_asks_for_more_is_not_covered_by_an_earlier_consent() {
    const ANNOTATOR: &str = r#"
        id = "acme.status"
        name = "Status"
        version = "1.0.0"
        api_version = 2
        kinds = ["annotations"]
        capabilities = ["process"]
        [annotations]
        ancestor_markers = [".git"]
        [process]
        scope = "ancestor_root"
        allowed_programs = ["git", "hg"]
    "#;
    const SIDEBAR: &str = r#"
        id = "acme.peers"
        name = "Peers"
        version = "1.0.0"
        api_version = 3
        kinds = ["sidebar"]
        capabilities = ["unix_http"]
        [[sidebar.sections]]
        id = "peers"
        title = "PEERS"
        [unix_http]
        allowed_sockets = ["/run/demo/daemon.sock"]
        allowed_paths = ["/status"]
    "#;
    let permissions = |source: &str| {
        PluginManifest::from_toml_str(source)
            .unwrap_or_else(|error| panic!("{error}: {source}"))
            .permissions()
    };

    for (base, asks_for, from, to) in [
        (
            ANNOTATOR,
            "another program",
            r#"["git", "hg"]"#,
            r#"["git", "curl"]"#,
        ),
        (ANNOTATOR, "another root", r#"[".git"]"#, r#"[".config"]"#),
        (
            ANNOTATOR,
            "a capability",
            r#"["process"]"#,
            r#"["process", "fs"]"#,
        ),
        (
            SIDEBAR,
            "another socket",
            "/run/demo/daemon.sock",
            "/run/other/daemon.sock",
        ),
        (
            SIDEBAR,
            "another request",
            r#"["/status"]"#,
            r#"["/status", "/peers"]"#,
        ),
    ] {
        assert!(base.contains(from), "{asks_for}: fixture lacks {from}");
        let grown = permissions(&base.replace(from, to));
        assert!(
            !grown.is_subset(&permissions(base)),
            "{asks_for} must need consent again"
        );
    }

    let fewer_programs = permissions(&ANNOTATOR.replace(r#"["git", "hg"]"#, r#"["git"]"#));
    assert!(fewer_programs.is_subset(&permissions(ANNOTATOR)));
}

#[test]
fn a_category_or_topic_this_strata_does_not_know_never_stops_a_plugin_from_loading() {
    let listed = |extra: &str| {
        let source =
            VALID_MANIFEST.replacen("api_version = 1", &format!("api_version = 1\n{extra}"), 1);
        PluginManifest::from_toml_str(&source).expect("loads")
    };
    assert_eq!(listed("").category, None, "none is named");
    let known = listed("category = \"security\"\ntopics = [\"x509\", \"tls-1-3\"]");
    assert_eq!(known.category, Some(PluginCategory::Security));
    assert_eq!(shown_topics(&known.topics), ["x509", "tls-1-3"]);

    let newer = listed(
        "category = \"astronomy\"\n\
         topics = [\"Fonts\", \"a b\", \"-x\", \"ok\", \"ok\", \"1\", \"2\", \"3\", \"4\", \"5\"]",
    );
    assert_eq!(newer.category, Some(PluginCategory::Other));
    assert_eq!(shown_topics(&newer.topics), ["ok", "1", "2", "3", "4"]);
    let long = "a".repeat(25);
    assert!(shown_topics(&[long]).is_empty());
}

#[test]
fn rejects_oversized_preview_matcher_entries_and_manifest() {
    let base = PluginManifest::from_toml_str(VALID_MANIFEST).expect("base");

    let over_count: Vec<String> = (0..=MAX_PREVIEW_MATCHER_ENTRIES)
        .map(|i| format!("ext{i}"))
        .collect();
    for field in ["extensions", "mime_types", "filename_globs"] {
        let mut manifest = base.clone();
        let matcher = manifest.preview.as_mut().expect("preview");
        match field {
            "extensions" => matcher.extensions = over_count.clone(),
            "mime_types" => matcher.mime_types = over_count.clone(),
            _ => matcher.filename_globs = over_count.clone(),
        }
        let err = manifest
            .validate()
            .expect_err("over-count list must be rejected");
        assert!(
            matches!(
                err,
                ManifestError::Validation { ref message, .. }
                    if message.contains(&format!(
                        "[preview].{field} may contain at most {MAX_PREVIEW_MATCHER_ENTRIES} entries"
                    ))
            ),
            "unexpected error for {field} count: {err}"
        );
    }

    let over_long = "a".repeat(MAX_PREVIEW_MATCHER_ENTRY_BYTES + 1);
    for field in ["extensions", "mime_types", "filename_globs"] {
        let mut manifest = base.clone();
        let matcher = manifest.preview.as_mut().expect("preview");
        match field {
            "extensions" => matcher.extensions = vec![over_long.clone()],
            "mime_types" => matcher.mime_types = vec![over_long.clone()],
            _ => matcher.filename_globs = vec![over_long.clone()],
        }
        let err = manifest
            .validate()
            .expect_err("over-long entry must be rejected");
        assert!(
            matches!(
                err,
                ManifestError::Validation { ref message, .. }
                    if message.contains(&format!(
                        "[preview].{field} entries must be at most {MAX_PREVIEW_MATCHER_ENTRY_BYTES} bytes"
                    ))
            ),
            "unexpected error for {field} length: {err}"
        );
    }

    let mut at_cap = base;
    let matcher = at_cap.preview.as_mut().expect("preview");
    matcher.extensions = (0..MAX_PREVIEW_MATCHER_ENTRIES)
        .map(|i| format!("ext{i}"))
        .collect();
    matcher.mime_types = vec!["a".repeat(MAX_PREVIEW_MATCHER_ENTRY_BYTES)];
    matcher.filename_globs = vec!["a".repeat(MAX_PREVIEW_MATCHER_ENTRY_BYTES)];
    at_cap.validate().expect("at-cap matcher must pass");

    let oversized = " ".repeat(MAX_MANIFEST_BYTES + 1);
    let err = PluginManifest::from_toml_str(&oversized).expect_err("oversized manifest");
    assert!(
        matches!(
            err,
            ManifestError::Parse { ref message }
                if message.contains(&format!("manifest exceeds maximum size ({MAX_MANIFEST_BYTES} bytes)"))
        ),
        "unexpected error for oversized manifest: {err}"
    );
}

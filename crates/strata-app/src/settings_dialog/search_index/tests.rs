// SPDX-License-Identifier: MIT

#[cfg(feature = "plugins")]
use std::path::PathBuf;
use std::{ffi::OsString, rc::Rc};

use rune::Tx;
use strata_components::controls::settings_search::{
    Navigate, SearchIndex, SettingsSearch, SettingsSearchState,
};
use strata_core::model::ActionDefinition;
use strata_desktop::{
    keys::{
        Binding, Keymap, Map,
        bindings::{COPY, CUSTOM_ACTION_1, RENAME, SORT_BY},
    },
    settings::{KeymapOverrides, resolve_keymap},
};
use strata_fs::services::{
    ActionAvailability, ActionCatalog, ActionHandle, ActionLoadFailure, ActionProgram,
    ActionStoreError,
};

#[cfg(feature = "plugins")]
use strata_plugin_ir::{PluginDescriptor, PluginHealth, PluginManifest, PluginSource};

use super::{
    Availability, CUSTOM_ACTIONS, IndexInputs, IndexStamp, KEYBOARD_SHORTCUTS, TARGETS,
    build_index, build_index_in, section_heading,
};
#[cfg(feature = "plugins")]
use crate::settings_dialog::plugins;
use crate::settings_dialog::{actions, keyboard};

struct Harness {
    search: SettingsSearchState,
    index: SearchIndex,
    page: Option<String>,
    navigated: Option<Navigate>,
}

fn control() -> SettingsSearch<Harness> {
    SettingsSearch::new(
        "s",
        |h: &Harness| &h.search,
        |h: &mut Harness| &mut h.search,
        |h: &Harness| &h.index,
    )
    .on_navigate(|h: &mut Harness, to, _| {
        h.page = Some(to.page.clone());
        h.navigated = Some(to);
    })
}

fn query(index: &SearchIndex, text: &str) -> (Option<String>, Harness) {
    let mut h = Harness {
        search: SettingsSearchState::new(),
        index: index.clone(),
        page: None,
        navigated: None,
    };
    h.search.set_text(text);
    control().refresh(&mut h, &mut Tx::default());
    (h.page.clone(), h)
}

fn action(id: &str, name: &str, desc: Option<&str>) -> Rc<ActionHandle> {
    let d = desc.map_or_else(String::new, |d| format!("description = \"{d}\"\n"));
    let def = ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\n{d}enabled = true\nmenu = \"submenu\"\n[when]\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
    )).unwrap();
    Rc::new(ActionHandle {
        definition: def,
        directory: std::path::PathBuf::from(format!("/tmp/actions/{id}")),
        availability: ActionAvailability::Available(ActionProgram::Command {
            program: OsString::from("/usr/bin/true"),
            arguments: Vec::new(),
        }),
    })
}

fn all_avail() -> Availability {
    Availability {
        system: true,
        omarchy: true,
        udiskie: true,
        update_channel: true,
        update_release: true,
        update_notes: true,
    }
}

#[test]
fn shortcut_rows_never_take_a_query_from_a_setting() {
    crate::startup::install_key_library().unwrap();
    let avail = all_avail();
    let with = build_index(1, avail, &Keymap::defaults(), None, None);
    let mut only = with.clone();
    only.rows.retain(|r| r.group.is_none());

    let mut words: Vec<&str> = TARGETS
        .iter()
        .filter(|t| super::target_available(t, &avail))
        .flat_map(|t| {
            t.title
                .split_whitespace()
                .chain(t.aliases.split_whitespace())
                .chain(
                    t.section
                        .and_then(section_heading)
                        .into_iter()
                        .flat_map(str::split_whitespace),
                )
        })
        .collect();
    words.sort_unstable();
    words.dedup();

    let taken: Vec<_> = words
        .into_iter()
        .filter_map(|w| {
            let (sp, cp) = (query(&only, w).0, query(&with, w).0);
            (sp.is_some() && cp != sp).then(|| format!("{w}: {sp:?} -> {cp:?}"))
        })
        .collect();
    assert!(taken.is_empty(), "{taken:#?}");
    assert_eq!(query(&with, "Rename").0.as_deref(), Some("keyboard"));
}

#[test]
fn shortcuts_availability_aliases_localized_headings_and_actions_index_match_and_jump() {
    crate::startup::install_key_library().unwrap();
    let catalog = ActionCatalog::new(
        vec![
            action(
                "printer-mark",
                "Printer Mark",
                Some("Stamp PDFs with crop marks"),
            ),
            action("backup-zip", "Backup Zip", None),
        ],
        vec![ActionLoadFailure {
            directory: "missing-tool".into(),
            error: ActionStoreError::MissingProgram("exiftool".into()),
        }],
    );
    let mut ov = KeymapOverrides::default();
    ov.set_bindings(
        Map::Default,
        RENAME,
        ["F2", "<Control>e"]
            .into_iter()
            .map(|a| Binding::parse(a).unwrap())
            .collect(),
    );
    let keymap = resolve_keymap(&ov, None);
    let idx = build_index_in("en", 1, all_avail(), &keymap, Some(&catalog), None);
    let s = control();

    let (ren, copy, sort, slot, prt, bak, miss) = (
        keyboard::target_id(RENAME),
        keyboard::target_id(COPY),
        keyboard::target_id(SORT_BY),
        keyboard::target_id(CUSTOM_ACTION_1),
        actions::action_target_id("printer-mark"),
        actions::action_target_id("backup-zip"),
        actions::problem_target_id("missing-tool"),
    );

    for (q, page, shown, hidden) in [
        ("Ctrl+E", "keyboard", ren.as_str(), copy.as_str()),
        ("Sort chord", "keyboard", sort.as_str(), copy.as_str()),
        ("keybindings", "general", "hints", ""),
        ("luks", "general", "udiskie-unlock", "desktop"),
        ("正體中文", "general", "language", ""),
        ("crop marks", "actions", prt.as_str(), bak.as_str()),
        ("exiftool", "actions", miss.as_str(), prt.as_str()),
    ] {
        let (p, h) = query(&idx, q);
        assert_eq!(p.as_deref(), Some(page), "{q}");
        assert!(s.shows_row(&h, shown), "{q}");
        if !hidden.is_empty() {
            assert!(!s.shows_row(&h, hidden), "{q}");
        }
    }
    if strata_desktop::build_info::updater_enabled() {
        for (q, page, shown, hidden) in [
            ("Release channel", "updates", "channel", "release"),
            ("rollback", "updates", "release", "notes"),
            ("release notes", "updates", "notes", "release"),
        ] {
            let (p, h) = query(&idx, q);
            assert_eq!(p.as_deref(), Some(page), "{q}");
            assert!(s.shows_row(&h, shown), "{q}");
            assert!(!s.shows_row(&h, hidden), "{q}");
        }
    }
    assert_eq!(
        idx.pages.iter().any(|page| page.key == "plugins"),
        cfg!(feature = "plugins")
    );
    let (_, h_prt) = query(&idx, "Printer Mark");
    assert!(
        s.shows_page(&h_prt, "keyboard")
            && s.shows_row(&h_prt, &slot)
            && s.shows_row(&h_prt, KEYBOARD_SHORTCUTS)
    );

    // Availability flags gate updates & udiskie; localized headings match and jump even without udiskie.
    let gated = Availability {
        udiskie: false,
        update_channel: false,
        update_release: false,
        update_notes: false,
        ..all_avail()
    };
    let hidden_idx = build_index_in("en", 2, gated, &keymap, None, None);
    assert!(
        hidden_idx
            .rows
            .iter()
            .all(|r| r.key != "channel" && r.key != "udiskie-unlock")
    );
    for q in ["Release channel", "rollback", "release notes"] {
        assert!(query(&hidden_idx, q).1.search.no_results(), "{q}");
    }
    for (loc, text, page, row, sec) in [
        (
            "fr",
            "Intégration au bureau",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "de",
            "Desktop-Integration",
            "general",
            "desktop",
            "desktop-integration",
        ),
        (
            "ja",
            "デスクトップ統合",
            "general",
            "desktop",
            "desktop-integration",
        ),
        ("en", "File icons", "theme", "show-thumbnails", "file-icons"),
    ] {
        let i = build_index_in(loc, 1, gated, &keymap, None, None);
        let (p, mut h) = query(&i, text);
        assert!(
            p.as_deref() == Some(page) && s.shows_row(&h, row) && s.shows_section(&h, sec),
            "{loc}:{text}"
        );
        if row == "desktop" {
            assert!(s.jump(&mut h, &mut Tx::default()));
            assert_eq!(
                h.navigated,
                Some(Navigate {
                    page: "general".into(),
                    row: Some("desktop".into())
                })
            );
        }
    }

    // "problems" / localized "PROBLÈMES" surface only failures; broad vs specific custom actions; IndexStamp invalidation.
    for (loc, q) in [("en", "problems"), ("fr", "PROBLÈMES")] {
        let (_, h) = query(
            &build_index_in(loc, 2, all_avail(), &keymap, Some(&catalog), None),
            q,
        );
        assert!(s.shows_row(&h, &miss) && !s.shows_row(&h, &prt));
    }
    let (_, h_new) = query(&idx, "new custom action");
    assert!(!s.shows_row(&h_new, CUSTOM_ACTIONS) && !s.shows_row(&h_new, &prt));

    let healthy = ActionCatalog::new(
        vec![action("printer-mark", "Printer Mark", None)],
        Vec::new(),
    );
    let (rc_km, rc_a, rc_b) = (Rc::new(keymap), Rc::new(catalog), Rc::new(healthy));
    let stamp = IndexStamp::new(
        "en".into(),
        all_avail(),
        Some(Rc::clone(&rc_km)),
        Some(Rc::clone(&rc_a)),
        1,
    );
    assert!(stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_a),
            plugins: None,
            plugins_revision: 1,
        }
    ));
    assert!(!stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_b),
            plugins: None,
            plugins_revision: 1,
        }
    ));
    assert!(!stamp.matches(
        "en",
        &IndexInputs {
            avail: all_avail(),
            keymap: &rc_km,
            catalog: Some(&rc_a),
            plugins: None,
            plugins_revision: 2,
        }
    ));
}

#[cfg(feature = "plugins")]
const GIT_STATUS_MANIFEST: &str =
    include_str!("../../../../../data/plugins/strata.git-status/manifest.toml");

#[cfg(feature = "plugins")]
fn descriptor_from_toml(source: PluginSource, toml_src: &str) -> PluginDescriptor {
    let manifest = PluginManifest::from_toml_str(toml_src).expect("valid manifest");
    let settings = manifest.defaults.clone();
    PluginDescriptor {
        manifest,
        source,
        dir: PathBuf::from("/tmp/test-plugin"),
        messages: Default::default(),
        enabled: true,
        override_builtin: false,
        settings,
        health: PluginHealth::Active,
        metrics: Default::default(),
    }
}

#[cfg(feature = "plugins")]
#[test]
fn bundled_and_user_annotation_plugins_index_localized_and_fallback_keywords() {
    crate::startup::install_key_library().unwrap();
    let bundled = descriptor_from_toml(PluginSource::Bundled, GIT_STATUS_MANIFEST);
    let user = descriptor_from_toml(
        PluginSource::User,
        r#"
id = "user.custom-ann"
name = "Git Status"
version = "0.1.0"
api_version = 2
description = "Shows custom workspace markers."
entry = "init.luau"
kinds = ["annotations"]

[annotations]
ancestor_markers = [".marker"]

[[annotations.columns]]
id = "badge"
title = "Workspace Tag"

[[settings_schema]]
key = "chip_style"
label = "Chip style"
type = "bool"
"#,
    );
    let descriptors = [bundled, user];
    let keymap = Keymap::defaults();
    let s = control();

    let git_row = plugins::plugin_target_id("strata.git-status");
    let user_row = plugins::plugin_target_id("user.custom-ann");
    let chip_row = plugins::setting_target_id("strata.git-status", "chip_style");
    let exclude_row = plugins::setting_target_id("strata.git-status", "exclude_paths");
    let timeout_row = plugins::setting_target_id("strata.git-status", "timeout_ms");
    let user_chip_row = plugins::setting_target_id("user.custom-ann", "chip_style");

    for (loc, q, expected_row) in [
        ("en", "folder annotations", "plugins-enabled"),
        ("ja", "フォルダーの注釈", "plugins-enabled"),
        ("fr", "annotations de dossiers", "plugins-enabled"),
        ("ja", "Git ステータス", git_row.as_str()),
        ("ja", "Git Status", git_row.as_str()),
        ("ja", "注釈", git_row.as_str()),
        ("ja", "Annotations", git_row.as_str()),
        ("ja", "チップのスタイル", chip_row.as_str()),
        ("ja", "Chip style", chip_row.as_str()),
        ("ja", "ドット", chip_row.as_str()),
        ("ja", "Dots", chip_row.as_str()),
        ("ja", "除外パス", exclude_row.as_str()),
        ("ja", "Excluded paths", exclude_row.as_str()),
        ("ja", "Git タイムアウト", timeout_row.as_str()),
        ("ja", "Git timeout", timeout_row.as_str()),
        ("fr", "État Git", git_row.as_str()),
        ("fr", "Style des pastilles", chip_row.as_str()),
        ("fr", "Points", chip_row.as_str()),
        ("fr", "Chemins exclus", exclude_row.as_str()),
        ("ja", "Workspace Tag", user_row.as_str()),
        ("fr", "Workspace Tag", user_row.as_str()),
    ] {
        let idx = build_index_in(loc, 1, all_avail(), &keymap, None, Some(&descriptors));
        let (page, h) = query(&idx, q);
        assert_eq!(page.as_deref(), Some("plugins"), "{loc}:{q}");
        assert!(s.shows_row(&h, expected_row), "{loc}:{q} -> {expected_row}");
    }

    let fr_idx = build_index_in("fr", 1, all_avail(), &keymap, None, Some(&descriptors));
    let user_entry = fr_idx
        .rows
        .iter()
        .find(|r| r.key == user_row)
        .expect("user plugin row");
    assert_eq!(user_entry.title.as_deref(), Some("Git Status"));
    assert_eq!(user_entry.source_title, None);
    let user_field = fr_idx
        .rows
        .iter()
        .find(|r| r.key == user_chip_row)
        .expect("user field row");
    assert_eq!(user_field.title.as_deref(), Some("Chip style"));
    assert_eq!(user_field.source_title, None);
    let (_, h_fr_chip) = query(&fr_idx, "Style des pastilles");
    assert!(s.shows_row(&h_fr_chip, &chip_row));
    assert!(!s.shows_row(&h_fr_chip, &user_chip_row));
}

#[cfg(feature = "plugins")]
#[test]
fn sidebar_plugin_indexes_kind_sections_and_unix_http_keywords() {
    crate::startup::install_key_library().unwrap();
    let sidebar_plugin = descriptor_from_toml(
        PluginSource::Bundled,
        r#"
id = "strata.tailscale-sftp"
name = "Tailscale SFTP"
version = "1.0.0"
api_version = 3
description = "Browse Tailscale devices in the sidebar and connect over SFTP"
entry = "init.luau"
kinds = ["sidebar"]
capabilities = ["unix_http", "clipboard"]

[sidebar]
priority = 50

[[sidebar.sections]]
id = "tailscale"
title = "TAILSCALE"

[unix_http]
allowed_sockets = ["/run/tailscale/tailscaled.sock"]
allowed_paths = ["/localapi/v0/status"]
"#,
    );
    let descriptors = [sidebar_plugin];
    let keymap = Keymap::defaults();
    let s = control();
    let target = plugins::plugin_target_id("strata.tailscale-sftp");

    for (loc, q, plugins_only) in [
        ("en", "Sidebar", false),
        ("en", "TAILSCALE", true),
        ("en", "unix_http", true),
        ("en", "tailscaled.sock", true),
        ("en", "/localapi/v0/status", true),
        ("ja", "サイドバー", false),
        ("ja", "ローカルソケット", true),
        ("fr", "Barre latérale", false),
    ] {
        let idx = build_index_in(loc, 1, all_avail(), &keymap, None, Some(&descriptors));
        let (page, h) = query(&idx, q);
        if plugins_only {
            assert_eq!(page.as_deref(), Some("plugins"), "{loc}:{q}");
        }
        assert!(s.shows_row(&h, &target), "{loc}:{q} -> {target}");
    }
}

#[cfg(feature = "plugins")]
#[test]
fn search_plugin_indexes_label_and_kind_keyword() {
    crate::startup::install_key_library().unwrap();
    let search_plugin = descriptor_from_toml(
        PluginSource::Bundled,
        r#"
id = "strata.local-docs"
name = "Local Document Index"
version = "1.0.0"
api_version = 4
description = "Searches local documents"
entry = "init.luau"
kinds = ["search"]

[search]
label = "Documents"
"#,
    );
    let descriptors = [search_plugin];
    let keymap = Keymap::defaults();
    let s = control();
    let target = plugins::plugin_target_id("strata.local-docs");

    for (loc, q) in [("en", "Search"), ("en", "Documents"), ("ja", "検索")] {
        let idx = build_index_in(loc, 1, all_avail(), &keymap, None, Some(&descriptors));
        let (_, h) = query(&idx, q);
        assert!(s.shows_row(&h, &target), "{loc}:{q} -> {target}");
    }
}

#[cfg(feature = "plugins")]
#[test]
fn a_user_plugin_is_found_by_its_own_translation_and_by_its_english_text() {
    crate::startup::install_key_library().unwrap();
    let mut user = descriptor_from_toml(PluginSource::User, GIT_STATUS_MANIFEST);
    user.messages
        .insert("fr", br#"{"Git Status": "Mon arbre", "Dots": "Pastilles"}"#)
        .expect("valid catalog");
    let descriptors = [user];
    let keymap = Keymap::defaults();
    let index = build_index_in("fr", 1, all_avail(), &keymap, None, Some(&descriptors));
    let plugin_row = plugins::plugin_target_id("strata.git-status");
    let chip_row = plugins::setting_target_id("strata.git-status", "chip_style");
    for (text, expected) in [
        ("Mon arbre", &plugin_row),
        ("Git Status", &plugin_row),
        ("Pastilles", &chip_row),
        ("Dots", &chip_row),
    ] {
        let (_, hits) = query(&index, text);
        assert!(control().shows_row(&hits, expected), "{text}");
    }
}

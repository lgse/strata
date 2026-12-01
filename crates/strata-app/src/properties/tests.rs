// SPDX-License-Identifier: MIT

use std::{cell::RefCell, fs, os::unix::fs::PermissionsExt, path::Path, rc::Rc};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_core::model::Location;
use strata_fs::adapters::{bookmarks, directory_summary::DirectorySummary};

use super::{
    Dialog, Properties,
    actions::{self, PinAction, pin_action_for},
    measure::{directory_counts_label, measurement_warning_text, size_label},
    media::media_rows,
    permissions::{toggled_permission, with_execute_permissions},
};
use crate::{
    App,
    chooser::source::ChooserFileSource,
    commands::{self, Holds, On, Outcome},
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, PortalError, SelectedResult},
    raw_details, shell,
    sidebar::PinState,
    slots::Part,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, fixture, hosted, hosted_with_env, in_own_process, send_key, view::idle,
    },
};
use strata_preview::sandbox::{
    metadata::{Chapter, MediaMetadata, SubtitleTrack},
    raw_metadata::RawMetadata,
};

const MODULE: &str = "properties::tests";

fn open_fixture(host: &mut Offscreen, root: &Path) {
    host.app().open(Location::local(root));
    let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, listed), "the folder is listed");
    while host.turn() {}
}

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let mounted = |host: &Offscreen| {
        host.elements()
            .iter()
            .any(|el| !el.exiting && el.key.as_deref() == Some(key))
    };
    assert!(host.run_until(PATIENCE, mounted), "{key} is mounted");
    let elements = host.runtime().elements();
    let el = elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .expect("element");
    let [x, y, w, h] = el.visible;
    (x + w / 2.0, y + h / 2.0)
}

fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn run_on(host: &mut Offscreen, on: On) -> Outcome {
    let mut out = Outcome::Declined;
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        out = commands::run(app, "properties", on, tx);
    });
    idle(host);
    out
}

fn populate_sized_folder(root: &Path) {
    let sized = root.join("sized-folder");
    fs::create_dir_all(sized.join("nested")).expect("nested");
    fs::create_dir_all(sized.join(".hidden/visible")).expect("hidden visible");
    fs::write(sized.join("top.txt"), b"abc").expect("top.txt");
    fs::write(sized.join("nested/child.txt"), b"12345").expect("child.txt");
    fs::write(sized.join("nested/.hidden.txt"), b"1234567").expect(".hidden.txt");
    fs::write(sized.join(".hidden/visible/file.txt"), b"123").expect("file.txt");
    std::os::unix::fs::symlink(&sized, sized.join("nested/loop")).expect("loop symlink");
    std::os::unix::fs::symlink(root.join("todo.txt"), sized.join("outside"))
        .expect("outside symlink");
}

fn has_a11y_node(node: &serde_json::Value, role: &str, name: &str, state: Option<&str>) -> bool {
    let matches_self = node.get("role").and_then(|v| v.as_str()) == Some(role)
        && node.get("name").and_then(|v| v.as_str()) == Some(name)
        && state.is_none_or(|wanted| {
            node.get("states")
                .and_then(|v| v.as_array())
                .is_some_and(|states| states.iter().any(|s| s.as_str() == Some(wanted)))
        });
    matches_self
        || node
            .get("children")
            .and_then(|v| v.as_array())
            .is_some_and(|children| {
                children
                    .iter()
                    .any(|child| has_a11y_node(child, role, name, state))
            })
}

#[test]
fn summary_and_permission_helpers_format_truncated_counts_warnings_and_bits() {
    let mut summary = DirectorySummary {
        total_size: 18,
        item_count: 7,
        visible_file_count: 4,
        visible_folder_count: 3,
        ..DirectorySummary::default()
    };
    assert_eq!(
        (
            size_label(&summary),
            directory_counts_label(&summary),
            measurement_warning_text(&summary),
        ),
        ("18 B".to_owned(), "4 files, 3 folders".to_owned(), None),
    );

    summary.issues.unreadable = true;
    summary.issues.depth_limited = true;
    let warning = measurement_warning_text(&summary).expect("warning");
    assert_eq!(
        (size_label(&summary), directory_counts_label(&summary)),
        ("≥ 18 B".to_owned(), "≥ 4 files, ≥ 3 folders".to_owned()),
    );
    assert!(
        warning.starts_with("Totals are incomplete.\n")
            && warning.contains("Some folders or entries couldn't be read.")
            && warning.contains("64-level nesting limit")
    );
    assert_eq!(
        (
            toggled_permission(0o644, 0o100),
            with_execute_permissions(0o644, true),
            with_execute_permissions(0o755, false),
        ),
        (0o744, 0o755, 0o644),
    );
}

#[test]
fn pin_action_hides_for_files_trash_and_standard_places() {
    let folder = Location::local(Path::new("/tmp/custom-folder"));
    let trash = Location::uri("trash:///");
    let cases = [
        (&folder, true, PinState::Available, Some(PinAction::Pin)),
        (&folder, true, PinState::Pinned, Some(PinAction::Unpin)),
        (&folder, true, PinState::Unavailable, None),
        (&folder, false, PinState::Available, None),
        (&trash, true, PinState::Available, None),
    ];
    for (location, is_dir, state, expected) in cases {
        assert_eq!(pin_action_for(location, is_dir, state), expected);
    }
}

fn single_state(host: &Offscreen) -> Option<(&str, bool, bool)> {
    let Some(Dialog::Single(single)) = &host.app().properties.dialog else {
        return None;
    };
    Some((&single.name, single.entry.is_some(), single.is_directory))
}

#[test]
fn all_four_command_routes_open_properties_and_escape_restores_focus() {
    hosted(
        MODULE,
        "all_four_command_routes_open_properties_and_escape_restores_focus",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let selected = host
                .app()
                .browser()
                .select_entries_by_name_at(0, &["todo.txt".to_owned()]);
            assert!(selected);
            while host.turn() {}

            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            press(&mut host, Key::Enter, alt);
            assert_eq!(
                (
                    host.app().properties.open,
                    <Properties as Part>::keyboard(host.app()),
                    has_a11y_node(&host.tree(), "button", "Close dialog", Some("focused")),
                ),
                (true, Some(Holds::Modal { field: false }), true),
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().properties.open);

            let id = shell::id_of(
                host.app(),
                &Location::local(folder.path().join("readme.md")),
            );
            assert_eq!(
                (run_on(&mut host, On::Row((0, id))), single_state(&host)),
                (Outcome::Ran, Some(("readme.md", true, false))),
            );
            let root_name = Location::local(folder.path()).display_name();
            assert_eq!(
                (run_on(&mut host, On::Column(0)), single_state(&host)),
                (Outcome::Ran, Some((root_name.as_str(), false, true))),
            );

            let place = Location::local(folder.path().join("documents"));
            assert_eq!(
                (run_on(&mut host, On::Place(place)), single_state(&host)),
                (Outcome::Ran, Some(("documents", false, true))),
            );

            press(&mut host, Key::Escape, Mods::default());
            let recent = run_on(&mut host, On::Place(Location::uri("recent:///")));
            assert_eq!((recent, host.app().properties.open), (Outcome::Ran, false));
        },
    );
}

#[test]
fn recursive_folder_and_selection_sizes_skip_symlinks_and_count_hidden() {
    hosted(
        MODULE,
        "recursive_folder_and_selection_sizes_skip_symlinks_and_count_hidden",
        |mut host| {
            let folder = fixture();
            populate_sized_folder(folder.path());
            open_fixture(&mut host, folder.path());

            let sized = folder.path().join("sized-folder");
            let id = shell::id_of(host.app(), &Location::local(&sized));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().properties.dialog, Some(Dialog::Single(s)) if !s.spinning)
            }));
            let Some(Dialog::Single(single)) = &host.app().properties.dialog else {
                panic!("expected single properties");
            };
            assert_eq!(
                (
                    single.size.as_str(),
                    single.contains.as_deref(),
                    single.warning.as_deref()
                ),
                ("18 B", Some("4 files, 1 folder"), None),
            );

            let both = host
                .app()
                .browser()
                .select_entries_by_name_at(0, &["sized-folder".to_owned(), "todo.txt".to_owned()]);
            assert!(both);
            while host.turn() {}
            assert_eq!(run_on(&mut host, On::Focus), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().properties.dialog, Some(Dialog::Selection(s)) if !s.spinning)
            }));
            let Some(Dialog::Selection(selection)) = &host.app().properties.dialog else {
                panic!("expected selection properties");
            };
            assert_eq!(
                (
                    selection.title.as_str(),
                    selection.contains.as_str(),
                    selection.warning.as_deref(),
                ),
                ("2 items selected", "5 files, 1 folder", None),
            );
        },
    );
}

#[test]
fn permission_bits_and_executable_checkbox_update_disk_mode() {
    hosted(
        MODULE,
        "permission_bits_and_executable_checkbox_update_disk_mode",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("todo.txt");
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).expect("chmod 644");
            open_fixture(&mut host, folder.path());

            let id = shell::id_of(host.app(), &Location::local(&target));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    &h.app().properties.dialog,
                    Some(Dialog::Single(s)) if s.permissions.sensitive()
                )
            }));
            let opened = host.app().properties.opened;

            click(&mut host, &format!("properties-{opened}-bit-owner-x"));
            assert!(host.run_until(PATIENCE, |_| {
                fs::metadata(&target).expect("meta").permissions().mode() & 0o100 != 0
            }));

            click(&mut host, &format!("properties-{opened}-executable"));
            assert!(host.run_until(PATIENCE, |_| {
                fs::metadata(&target).expect("meta").permissions().mode() & 0o111 == 0
            }));
        },
    );
}

#[test]
fn copy_path_and_rename_actions_follow_file_and_folder_rules() {
    hosted(
        MODULE,
        "copy_path_and_rename_actions_follow_file_and_folder_rules",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let doc_path = folder.path().join("documents");
            let doc_id = shell::id_of(host.app(), &Location::local(&doc_path));
            assert_eq!(run_on(&mut host, On::Row((0, doc_id))), Outcome::Ran);
            let opened = host.app().properties.opened;
            click(&mut host, &format!("properties-{opened}-copy-path"));
            assert!(matches!(
                &host.app().properties.dialog,
                Some(Dialog::Single(s)) if s.copied
            ));

            let file_path = folder.path().join("readme.md");
            let file_id = shell::id_of(host.app(), &Location::local(&file_path));
            assert_eq!(run_on(&mut host, On::Row((0, file_id))), Outcome::Ran);
            let opened = host.app().properties.opened;
            click(&mut host, &format!("properties-{opened}-rename"));
            assert!(!host.app().properties.open);
            assert!(host.app().rename.state.has_keyboard());
        },
    );
}

#[test]
fn open_action_on_executable_settles_run_confirmation_immediately() {
    let no_applications = tempfile::tempdir().expect("empty data dirs");
    hosted_with_env(
        (
            MODULE,
            "open_action_on_executable_settles_run_confirmation_immediately",
        ),
        &[("XDG_DATA_DIRS", no_applications.path().as_os_str())],
        |mut host| {
            let folder = fixture();
            let program = folder.path().join("tool.bin");
            fs::write(&program, b"\x7fELF").expect("write program");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).expect("chmod 755");
            open_fixture(&mut host, folder.path());

            let selected = host
                .app()
                .browser()
                .select_entries_by_name_at(0, &["tool.bin".to_owned()]);
            assert!(selected);
            while host.turn() {}

            let alt = Mods {
                alt: true,
                ..Mods::default()
            };
            press(&mut host, Key::Enter, alt);
            let opened = host.app().properties.opened;
            let (x, y) = center_of(&mut host, &format!("properties-{opened}-open"));
            host.runtime().pointer_move(x, y);
            host.runtime().pointer_down(x, y);
            host.runtime().frame(1.0 / 60.0);
            host.runtime().pointer_up(x, y);
            host.runtime().frame(1.0 / 60.0);
            assert_eq!(
                (host.app().properties.open, host.app().has_queued_changes()),
                (false, false),
            );
            let asks = host.run_until(PATIENCE, |host| {
                has_a11y_node(&host.tree(), "dialog", "Run this program?", None)
            });
            assert!(asks, "opening the program asks first");

            press(&mut host, Key::Escape, Mods::default());
            assert!(!has_a11y_node(
                &host.tree(),
                "dialog",
                "Run this program?",
                None,
            ));
        },
    );
}

fn is_mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|el| !el.exiting && el.key.as_deref() == Some(key))
}

fn find_a11y_node<'a>(
    node: &'a serde_json::Value,
    role: &str,
    name: &str,
) -> Option<&'a serde_json::Value> {
    if node.get("role").and_then(|v| v.as_str()) == Some(role)
        && node.get("name").and_then(|v| v.as_str()) == Some(name)
    {
        return Some(node);
    }
    node.get("children")
        .and_then(|v| v.as_array())?
        .iter()
        .find_map(|child| find_a11y_node(child, role, name))
}

fn assert_chooser_properties_actions(host: &Offscreen, opened: u64, title: &str) {
    let tree = host.tree();
    let dialog = find_a11y_node(&tree, "dialog", title).expect("properties dialog");
    assert!(is_mounted(host, &format!("properties-{opened}-rename")));
    assert!(is_mounted(host, &format!("properties-{opened}-copy-path")));
    assert!(!is_mounted(host, &format!("properties-{opened}-open")));
    assert!(!is_mounted(host, &format!("properties-{opened}-pin")));
    assert!(!has_a11y_node(dialog, "button", "Open", None));
    assert!(!has_a11y_node(dialog, "button", "Pin", None));
    assert!(!has_a11y_node(dialog, "button", "Unpin", None));
}

type Chosen = Rc<RefCell<Option<Result<SelectedResult, PortalError>>>>;

fn chooser_host(initial_directory: &Path) -> (Offscreen, Chosen) {
    let settings = startup::load_settings();
    let ui = UiThread::claim().expect("UI thread");
    let chosen: Chosen = Rc::new(RefCell::new(None));
    let slot = chosen.clone();
    let request = ChooserRequest {
        token: "properties-chooser-test".into(),
        title: "Choose".into(),
        accept_label: "Open".into(),
        modal: true,
        parent: None,
        parent_size_hint: None,
        initial_directory: initial_directory.to_path_buf(),
        kind: ChooserKind::Open {
            multiple: false,
            directory: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    };
    let app = App::new_chooser(
        &ui,
        settings,
        (
            request,
            ChooserFileSource::new(None),
            None,
            Box::new(move |res| *slot.borrow_mut() = Some(res)),
        ),
    );
    let mut host = Offscreen::from_app(ui, app, (1200.0, 800.0));
    open_fixture(&mut host, initial_directory);
    (host, chosen)
}

#[test]
fn chooser_properties_hides_open_and_pin_and_blocks_premature_accept() {
    let name = "chooser_properties_hides_open_and_pin_and_blocks_premature_accept";
    in_own_process(&format!("{MODULE}::{name}"), &[], || {
        let folder = fixture();
        let pinned_dir = folder.path().join("pinned-folder");
        fs::create_dir(&pinned_dir).expect("pinned folder");
        let pinned_loc = Location::local(&pinned_dir);
        let bookmarks_path = bookmarks::pinned_places_path();
        fs::create_dir_all(bookmarks_path.parent().expect("bookmarks dir")).expect("mkdir");
        fs::write(
            &bookmarks_path,
            bookmarks::serialize_pinned_places(&[(pinned_loc.clone(), "pinned-folder".into())]),
        )
        .expect("write bookmarks");

        let (mut host, chosen) = chooser_host(folder.path());

        let file_id = shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
        assert_eq!(run_on(&mut host, On::Row((0, file_id))), Outcome::Ran);
        assert_chooser_properties_actions(&host, host.app().properties.opened, "todo.txt");
        host.runtime().update(actions::open_clicked);
        idle(&mut host);
        assert!(host.app().properties.open);
        assert!(chosen.borrow().is_none(), "chooser must not accept");

        let doc_loc = Location::local(folder.path().join("documents"));
        assert_eq!(host.app().sidebar.pin_state(&doc_loc), PinState::Available);
        let doc_id = shell::id_of(host.app(), &doc_loc);
        assert_eq!(run_on(&mut host, On::Row((0, doc_id))), Outcome::Ran);
        assert_chooser_properties_actions(&host, host.app().properties.opened, "documents");
        host.runtime().update(|app, _| actions::pin_clicked(app));
        idle(&mut host);
        assert!(host.app().properties.open);
        assert_eq!(host.app().sidebar.pin_state(&doc_loc), PinState::Available);

        assert_eq!(host.app().sidebar.pin_state(&pinned_loc), PinState::Pinned);
        let pinned_id = shell::id_of(host.app(), &pinned_loc);
        assert_eq!(run_on(&mut host, On::Row((0, pinned_id))), Outcome::Ran);
        assert_chooser_properties_actions(&host, host.app().properties.opened, "pinned-folder");
        host.runtime().update(|app, _| actions::unpin_clicked(app));
        idle(&mut host);
        assert!(host.app().properties.open);
        assert_eq!(host.app().sidebar.pin_state(&pinned_loc), PinState::Pinned);
        assert!(chosen.borrow().is_none(), "chooser stays open");
    });
}

#[test]
fn normal_browser_properties_shows_and_wires_open_and_pin_for_folders() {
    hosted(
        MODULE,
        "normal_browser_properties_shows_and_wires_open_and_pin_for_folders",
        |mut host| {
            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let doc_loc = Location::local(folder.path().join("documents"));
            let doc_id = shell::id_of(host.app(), &doc_loc);
            assert_eq!(host.app().sidebar.pin_state(&doc_loc), PinState::Available);
            assert_eq!(run_on(&mut host, On::Row((0, doc_id))), Outcome::Ran);
            let opened = host.app().properties.opened;
            let tree = host.tree();
            assert!(is_mounted(&host, &format!("properties-{opened}-open")));
            assert!(is_mounted(&host, &format!("properties-{opened}-pin")));
            assert!(has_a11y_node(&tree, "button", "Open", None));
            assert!(has_a11y_node(&tree, "button", "Pin", None));

            click(&mut host, &format!("properties-{opened}-pin"));
            assert!(!host.app().properties.open);
            assert!(host.run_until(PATIENCE, |h| {
                h.app().sidebar.pin_state(&doc_loc) == PinState::Pinned
            }));

            assert_eq!(run_on(&mut host, On::Row((0, doc_id))), Outcome::Ran);
            let opened = host.app().properties.opened;
            assert!(has_a11y_node(&host.tree(), "button", "Unpin", None));
            click(&mut host, &format!("properties-{opened}-pin"));
            assert!(host.run_until(PATIENCE, |h| {
                h.app().sidebar.pin_state(&doc_loc) == PinState::Available
            }));
        },
    );
}

#[test]
fn media_and_raw_rows_format_streams_tracks_and_camera_fields() {
    let media = MediaMetadata {
        dimensions: Some((320, 180)),
        duration: Some(3661.4),
        bitrate: Some(1_500_000.0),
        video_codec: Some("h264".into()),
        frame_rate: Some(24.0),
        audio_codec: Some("aac".into()),
        sample_rate: Some(48_000.0),
        channels: Some(2),
        subtitle_tracks: vec![SubtitleTrack {
            language: Some("en".into()),
        }],
        chapters: vec![Chapter {
            start: 0.0,
            end: 10.0,
            title: None,
        }],
        ..MediaMetadata::default()
    };
    let expected_media = vec![
        ("RESOLUTION", "320 × 180 pixels".into()),
        ("DURATION", "1:01:01".into()),
        ("BITRATE", "1.50 Mb/s".into()),
        ("VIDEO CODEC", "h264".into()),
        ("FRAME RATE", "24.00 fps".into()),
        ("AUDIO CODEC", "aac".into()),
        ("SAMPLE RATE", "48.0 kHz".into()),
        ("CHANNELS", "2 (Stereo)".into()),
        ("SUBTITLES", "1 (en)".into()),
        ("CHAPTERS", "1".into()),
    ];
    assert_eq!(media_rows(&media), expected_media);

    let raw = RawMetadata {
        dimensions: Some((600, 400)),
        camera: Some("Strata Test Camera".into()),
        lens: Some("Synthetic 50mm lens".into()),
        focal_length: Some(50.0),
        shutter_speed: Some(0.004),
        iso: Some(400.0),
        gps: Some((-12.5, -45.25)),
    };
    let expected_raw = [
        ("DIMENSIONS", "600 × 400 pixels".into()),
        ("CAMERA", "Strata Test Camera".into()),
        ("LENS", "Synthetic 50mm lens".into()),
        ("FOCAL LENGTH", "50 mm".into()),
        ("SHUTTER SPEED", "1/250 s".into()),
        ("ISO", "400".into()),
        ("GPS COORDINATES", "-12.500000, -45.250000".into()),
    ];
    assert_eq!(raw_details::rows(&raw), expected_raw);
    assert!(
        raw_details::default_rows()
            .iter()
            .all(|(_, val)| val == "N/A")
    );
}

#[test]
fn properties_header_shows_saved_customizations_file_icons_and_refreshes_live() {
    use strata_components::{
        contract::{EntryKind, OwnedGlyph},
        thumbnails::GLYPH,
    };
    use strata_core::model::{FolderColor, FolderColorValue};

    hosted(
        MODULE,
        "properties_header_shows_saved_customizations_file_icons_and_refreshes_live",
        |mut host| {
            let folder = fixture();
            let docs = folder.path().join("documents");
            let rust_file = folder.path().join("lib.rs");
            fs::write(&rust_file, "pub fn hi() {}\n").expect("rust file");
            open_fixture(&mut host, folder.path());

            let red = FolderColorValue::Preset(FolderColor::Red);
            let green = FolderColorValue::Preset(FolderColor::Green);
            let expected_red = crate::slots::color_of(&red);
            let expected_green = crate::slots::color_of(&green);

            host.runtime().update(|app: &mut App, _| {
                shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&docs), Some(&red));
                    settings.set_item_icon(&docs, Some("strata-terminal"));
                });
            });
            idle(&mut host);

            // 1. Customized folder shows saved color + bundled icon in Properties header.
            let docs_id = shell::id_of(host.app(), &Location::local(&docs));
            assert_eq!(run_on(&mut host, On::Row((0, docs_id))), Outcome::Ran);
            let header_icon = |host: &Offscreen| match &host.app().properties.dialog {
                Some(Dialog::Single(single)) => single.header_icon.clone(),
                _ => panic!("expected Single Properties dialog"),
            };
            let initial = header_icon(&host);
            assert_eq!(initial.kind, EntryKind::Folder);
            assert_eq!(initial.icon, crate::entry_icon::FOLDER);
            assert_eq!(initial.color, expected_red);
            assert_eq!(
                initial.glyph,
                Some(OwnedGlyph::Icon("strata-terminal".into()))
            );
            let dialog_key = format!("properties-{}-dialog", host.app().properties.opened);
            let dialog_needle = format!("/{dialog_key}/");
            assert!(
                host.elements().iter().any(|el| {
                    !el.exiting
                        && el.path.contains(&dialog_needle)
                        && el.key.as_deref() == Some(GLYPH)
                }),
                "Properties header mounts the customized folder glyph"
            );

            // 2. Live customization change updates open Properties header via Part::customized.
            host.runtime().update(|app: &mut App, _| {
                shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&docs), Some(&green));
                    settings.set_item_icon(&docs, Some("emoji:🚀"));
                });
            });
            idle(&mut host);
            let live_emoji = header_icon(&host);
            assert_eq!(live_emoji.color, expected_green);
            assert_eq!(live_emoji.glyph, Some(OwnedGlyph::Emoji("🚀".into())));
            assert!(
                host.elements().iter().any(|el| {
                    !el.exiting
                        && el.path.contains(&dialog_needle)
                        && el.text.as_deref() == Some("🚀")
                }),
                "live customization renders the updated emoji inside the open Properties header"
            );

            // 3. Clearing customization reverts the open Properties header live.
            host.runtime().update(|app: &mut App, _| {
                shell::change_customization(app, |settings| {
                    settings.clear_item_customization(&docs);
                });
            });
            idle(&mut host);
            let cleared = header_icon(&host);
            assert_eq!(cleared.color, None);
            assert_eq!(cleared.glyph, None);
            assert!(
                !host.elements().iter().any(|el| {
                    !el.exiting
                        && el.path.contains(&dialog_needle)
                        && el.text.as_deref() == Some("🚀")
                }),
                "clearing customization removes the emoji from the open Properties header"
            );

            // 4. Uncustomized Rust file uses its Catppuccin icon key, and live file customization applies.
            press(&mut host, Key::Escape, Mods::default());
            let rust_id = shell::id_of(host.app(), &Location::local(&rust_file));
            assert_eq!(run_on(&mut host, On::Row((0, rust_id))), Outcome::Ran);
            let rust_header = header_icon(&host);
            assert_eq!(rust_header.kind, EntryKind::File);
            assert_eq!(rust_header.icon, crate::entry_icon::catppuccin::RUST);
            assert_eq!(rust_header.color, None);
            assert_eq!(rust_header.glyph, None);

            host.runtime().update(|app: &mut App, _| {
                shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&rust_file), Some(&red));
                    settings.set_item_icon(&rust_file, Some("strata-file-code"));
                });
            });
            idle(&mut host);
            let custom_file = header_icon(&host);
            assert_eq!(custom_file.color, expected_red);
            assert_eq!(
                custom_file.glyph,
                Some(OwnedGlyph::Icon("strata-file-code".into()))
            );

            // 5. Location-only Properties (e.g. Sidebar place / column) also reads customization.
            press(&mut host, Key::Escape, Mods::default());
            host.runtime().update(|app: &mut App, _| {
                shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&docs), Some(&green));
                });
            });
            idle(&mut host);
            assert_eq!(
                run_on(&mut host, On::Place(Location::local(&docs))),
                Outcome::Ran
            );
            let place_header = header_icon(&host);
            assert_eq!(place_header.kind, EntryKind::Folder);
            assert_eq!(place_header.color, expected_green);
            assert_eq!(place_header.glyph, None);
        },
    );
}

fn find_el<'a>(elements: &'a [rune::ElementInfo], key: &str) -> &'a rune::ElementInfo {
    elements
        .iter()
        .find(|el| !el.exiting && el.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("expected live element keyed {key:?}"))
}

fn detail_row_pair<'a>(
    elements: &'a [rune::ElementInfo],
    heading: &str,
) -> (&'a rune::ElementInfo, &'a rune::ElementInfo) {
    let label = elements
        .iter()
        .find(|el| !el.exiting && el.label.as_deref() == Some(heading))
        .unwrap_or_else(|| panic!("expected detail row heading {heading:?}"));
    let row_parent = label.parent.expect("detail row heading sits inside a row");
    let value = elements
        .iter()
        .find(|el| {
            !el.exiting
                && el.parent == Some(row_parent)
                && el.label.as_deref() != Some(heading)
                && el.text.is_some()
        })
        .unwrap_or_else(|| panic!("expected value sibling for detail row {heading:?}"));
    (label, value)
}

fn assert_detail_heading_aligned(
    host: &Offscreen,
    heading: &str,
    expect_multiline: bool,
    context: &str,
) {
    let look = &host.app().look;
    let value_line = strata_kit::typography::line_of(look.kit.ty.ui);
    let heading_line = strata_kit::typography::line_of(look.ty.heading);
    let expected_offset = ((value_line - heading_line) * 0.5).max(0.0);
    let elements = host.elements();
    let (label, value) = detail_row_pair(&elements, heading);
    let top_delta = label.rect[1] - value.rect[1];
    assert!(
        (top_delta - expected_offset).abs() <= 1.5,
        "{context}: {heading} top offset {top_delta:.1} must match optical line-1 offset {expected_offset:.1} (label={:?}, value={:?})",
        label.rect,
        value.rect
    );
    if expect_multiline {
        assert!(
            value.rect[3] >= value_line * 1.8,
            "{context}: expected {heading} value to wrap across multiple lines, got height {:.1} (line={value_line:.1})",
            value.rect[3]
        );
        let label_mid = label.rect[1] + label.rect[3] * 0.5;
        let value_mid = value.rect[1] + value.rect[3] * 0.5;
        assert!(
            label_mid < value_mid - 2.0,
            "{context}: {heading} label midpoint {label_mid:.1} must stay near line 1 above multi-line value midpoint {value_mid:.1}"
        );
    }
}

#[test]
fn long_filename_bounds_header_keeps_body_visible_and_top_aligns_detail_labels() {
    const LONG_NAME: &str = "super-long-filename-that-should-wrap-or-truncate-cleanly-across-columns-list-icons-and-properties-dialog-0123456789-abcdefghijklmnopqrstuvwxyz-end.txt";

    hosted(
        MODULE,
        "long_filename_bounds_header_keeps_body_visible_and_top_aligns_detail_labels",
        |mut host| {
            let folder = fixture();
            let deep = folder
                .path()
                .join("deep-parent-directory-segment")
                .join("nested-archive-subfolder")
                .join("long-location-branch-name")
                .join("extra-nested-directory-for-multiline-location");
            fs::create_dir_all(&deep).expect("create deep directory");
            let file = deep.join(LONG_NAME);
            fs::write(&file, b"hello").expect("write long filename");

            open_fixture(&mut host, &deep);
            let id = shell::id_of(host.app(), &Location::local(&file));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);
            let opened = host.app().properties.opened;

            // Narrow/short 360x320 viewport: header stays capped and body retains usable space.
            host.runtime().set_viewport((360.0, 320.0), 1.0);
            idle(&mut host);

            let elements = host.elements();
            let dialog = find_el(&elements, &format!("properties-{opened}-dialog"));
            let title = find_el(&elements, &format!("properties-{opened}-title"));
            let body = find_el(&elements, &format!("properties-{opened}-body"));
            let (location_label, _) = detail_row_pair(&elements, "LOCATION");
            let max_title_h = 2.0 * strata_kit::typography::line_of(host.app().look.ty.title) + 1.0;
            let header_h = body.rect[1] - dialog.rect[1];

            assert!(
                find_a11y_node(&host.tree(), "dialog", LONG_NAME).is_some(),
                "dialog accessible name must keep the full unclipped filename"
            );
            assert!(
                title.truncate && title.text_cut && title.rect[3] <= max_title_h,
                "long filename title must clamp within two lines ({max_title_h:.1}): rect={:?}, truncate={}, cut={}",
                title.rect,
                title.truncate,
                title.text_cut
            );
            assert!(
                body.rect[3] >= 120.0 && body.rect[3] > header_h,
                "properties body height {:.1} was crushed by header height {:.1}",
                body.rect[3],
                header_h
            );
            assert!(
                location_label.visible[3] >= location_label.rect[3] - 0.5,
                "LOCATION must be visible in the body viewport without scrolling: visible={:?}, rect={:?}",
                location_label.visible,
                location_label.rect
            );

            // Wide 1200x760 viewport at default and scaled text sizes: LOCATION top-aligns with
            // line 1 of its wrapped path while single-line rows stay optically aligned.
            host.runtime().set_viewport((1200.0, 760.0), 1.0);
            idle(&mut host);
            assert_detail_heading_aligned(&host, "LOCATION", true, "1200x760 text_size=13");
            assert_detail_heading_aligned(&host, "HIDDEN", false, "1200x760 text_size=13");

            host.runtime().update(|app: &mut App, _| {
                shell::saved(app)
                    .change(|s| s.text_size = strata_desktop::settings::TextSize::new(24));
                shell::follow_look(app);
            });
            idle(&mut host);
            assert_detail_heading_aligned(&host, "LOCATION", true, "1200x760 text_size=24");
            assert_detail_heading_aligned(&host, "HIDDEN", false, "1200x760 text_size=24");
        },
    );
}

fn executable_visible_text(host: &Offscreen, opened: u64) -> String {
    let prefix = format!("/properties-{opened}-executable/");
    host.elements()
        .iter()
        .find(|el| !el.exiting && el.path.contains(&prefix) && el.key.as_deref() == Some("label"))
        .and_then(|el| el.text.clone())
        .expect("executable checkbox visible label")
}

fn drag_select_element(host: &mut Offscreen, el: &rune::ElementInfo) {
    let [x, y, w, h] = el.visible;
    let mid_y = y + h * 0.5;
    let start_x = x + 1.0;
    let end_x = x + w - 1.0;
    host.runtime().pointer_move(start_x, mid_y);
    host.runtime().pointer_down(start_x, mid_y);
    host.runtime().pointer_move(end_x, mid_y);
    host.runtime().pointer_up(end_x, mid_y);
    idle(host);
}

fn resize_window(host: &mut Offscreen, size: (f32, f32)) {
    host.runtime().set_viewport(size, 1.0);
    host.runtime().frame(0.016);
    host.runtime().frame(0.016);
    idle(host);
}

#[test]
fn narrow_properties_shortens_executable_label_and_keeps_full_accessible_name() {
    const FULL_LABEL: &str = "Allow executing file as a program (+x)";
    const COMPACT_LABEL: &str = "Executable (+x)";

    hosted(
        MODULE,
        "narrow_properties_shortens_executable_label_and_keeps_full_accessible_name",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("todo.txt");
            fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).expect("chmod 644");
            open_fixture(&mut host, folder.path());

            let id = shell::id_of(host.app(), &Location::local(&target));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(
                    &h.app().properties.dialog,
                    Some(Dialog::Single(s)) if s.permissions.sensitive()
                )
            }));
            let opened = host.app().properties.opened;

            // Wide viewport: shows the full label visually and exposes it to assistive technology.
            resize_window(&mut host, (1200.0, 760.0));
            assert_eq!(executable_visible_text(&host, opened), FULL_LABEL);
            assert!(has_a11y_node(&host.tree(), "check-box", FULL_LABEL, None));

            // Narrow viewport: shortens the visible text while preserving the full accessible name.
            resize_window(&mut host, (360.0, 760.0));
            assert_eq!(executable_visible_text(&host, opened), COMPACT_LABEL);
            assert!(has_a11y_node(&host.tree(), "check-box", FULL_LABEL, None));
            assert!(!has_a11y_node(
                &host.tree(),
                "check-box",
                COMPACT_LABEL,
                None
            ));

            // Clicking the compact checkbox still updates execute permissions on disk.
            click(&mut host, &format!("properties-{opened}-executable"));
            assert!(host.run_until(PATIENCE, |_| {
                fs::metadata(&target).expect("meta").permissions().mode() & 0o111 != 0
            }));

            // Widening back restores the full visible label.
            resize_window(&mut host, (1200.0, 760.0));
            assert_eq!(executable_visible_text(&host, opened), FULL_LABEL);
            assert!(has_a11y_node(&host.tree(), "check-box", FULL_LABEL, None));
        },
    );
}

#[test]
fn properties_media_and_raw_metadata_values_can_be_selected_and_copied() {
    hosted(
        MODULE,
        "properties_media_and_raw_metadata_values_can_be_selected_and_copied",
        |mut host| {
            let clipboard = rune::clipboard::memory();
            host.runtime().use_clipboard(&clipboard);

            let folder = fixture();
            open_fixture(&mut host, folder.path());

            let id = shell::id_of(host.app(), &Location::local(folder.path().join("todo.txt")));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);

            // Populate media metadata rows on the open Properties dialog.
            host.runtime().update(|app: &mut App, _| {
                if let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() {
                    single.media = super::media::Section::Media(vec![
                        ("RESOLUTION", "1920 × 1080 pixels".into()),
                        ("VIDEO CODEC", "h264".into()),
                    ]);
                }
            });
            idle(&mut host);

            let elements = host.elements();
            let (_, codec_val) = detail_row_pair(&elements, "VIDEO CODEC");
            let codec_el = codec_val.clone();
            drag_select_element(&mut host, &codec_el);
            assert_eq!(host.runtime().selected_text().as_deref(), Some("h264"));

            let cmd = Mods {
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('c'), cmd);
            assert_eq!(
                clipboard.text().as_deref().map(String::as_str),
                Some("h264"),
                "Ctrl+C must copy selected media metadata value"
            );

            // Switch to RAW metadata rows and verify GPS coordinates can be drag-selected and copied.
            let raw = RawMetadata {
                camera: Some("Strata Test Camera".into()),
                gps: Some((-12.5, -45.25)),
                ..RawMetadata::default()
            };
            host.runtime().update(|app: &mut App, _| {
                if let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() {
                    single.media = super::media::Section::Raw(Box::new(raw_details::rows(&raw)));
                }
            });
            idle(&mut host);

            let elements = host.elements();
            let (_, gps_val) = detail_row_pair(&elements, "GPS COORDINATES");
            let gps_el = gps_val.clone();
            drag_select_element(&mut host, &gps_el);
            assert_eq!(
                host.runtime().selected_text().as_deref(),
                Some("-12.500000, -45.250000")
            );

            press(&mut host, Key::Command('c'), cmd);
            assert_eq!(
                clipboard.text().as_deref().map(String::as_str),
                Some("-12.500000, -45.250000"),
                "Ctrl+C must copy selected RAW GPS value"
            );

            // Regular general-section rows remain non-selectable (matching main).
            let elements = host.elements();
            let (_, hidden_val) = detail_row_pair(&elements, "HIDDEN");
            let hidden_el = hidden_val.clone();
            drag_select_element(&mut host, &hidden_el);
            assert_eq!(host.runtime().selected_text(), None);
        },
    );
}

#[test]
fn open_properties_dialog_reformats_modified_timestamp_live_on_date_format_change() {
    use strata_core::util::{DateDisplay, DateFormat, modified_date_for_seconds, set_date_format};

    hosted(
        MODULE,
        "open_properties_dialog_reformats_modified_timestamp_live_on_date_format_change",
        |mut host| {
            let folder = fixture();
            let todo = folder.path().join("todo.txt");
            let docs = folder.path().join("documents");
            open_fixture(&mut host, folder.path());

            let set_live_format = |host: &mut Offscreen, format: DateFormat| {
                host.runtime().update(move |app: &mut App, tx: &mut Tx| {
                    shell::saved(app)
                        .change(|settings| settings.date_format = format.as_str().to_owned());
                    shell::sync_live_preferences(app, tx);
                });
                idle(host);
            };

            let single_modified = |host: &Offscreen| match &host.app().properties.dialog {
                Some(Dialog::Single(single)) => {
                    (single.modified_unix_seconds, single.modified.clone())
                }
                _ => panic!("expected Single Properties dialog"),
            };

            let assert_rendered_modified = |host: &Offscreen, expected: &str| {
                let elements = host.elements();
                let (_, modified_val) = detail_row_pair(&elements, "MODIFIED");
                assert_eq!(
                    modified_val.label.as_deref(),
                    Some(expected),
                    "rendered Properties MODIFIED row must match active date format"
                );
            };

            // 1. Single-file Properties opened from a listing row reformats live across formats.
            let todo_id = shell::id_of(host.app(), &Location::local(&todo));
            assert_eq!(run_on(&mut host, On::Row((0, todo_id))), Outcome::Ran);
            assert!(
                host.run_until(PATIENCE, |h| single_modified(h).0.is_some()),
                "Single Properties retains modified_unix_seconds"
            );
            let (seconds, initial_text) = single_modified(&host);
            let seconds = seconds.expect("known mtime");

            set_date_format(DateFormat::Relative);
            let expected_relative = modified_date_for_seconds(seconds, DateDisplay::Full);
            assert_eq!(initial_text, expected_relative);
            assert_rendered_modified(&host, &expected_relative);

            set_live_format(&mut host, DateFormat::Iso8601);
            let expected_iso = modified_date_for_seconds(seconds, DateDisplay::Full);
            assert_ne!(expected_iso, expected_relative);
            assert_eq!(single_modified(&host).1, expected_iso);
            assert_rendered_modified(&host, &expected_iso);

            set_live_format(&mut host, DateFormat::Long);
            let expected_long = modified_date_for_seconds(seconds, DateDisplay::Full);
            assert_ne!(expected_long, expected_iso);
            assert_eq!(single_modified(&host).1, expected_long);
            assert_rendered_modified(&host, &expected_long);

            set_live_format(&mut host, DateFormat::Relative);
            assert_eq!(single_modified(&host).1, expected_relative);
            assert_rendered_modified(&host, &expected_relative);

            // 2. Location-only Properties (populated asynchronously by apply_info) also reformats live.
            press(&mut host, Key::Escape, Mods::default());
            assert_eq!(
                run_on(&mut host, On::Place(Location::local(&docs))),
                Outcome::Ran
            );
            assert!(
                host.run_until(PATIENCE, |h| single_modified(h).0.is_some()),
                "location-only Properties captures modified_unix_seconds from apply_info"
            );
            let docs_seconds = single_modified(&host).0.expect("docs mtime");

            set_live_format(&mut host, DateFormat::Iso8601);
            let docs_iso = modified_date_for_seconds(docs_seconds, DateDisplay::Full);
            assert_eq!(single_modified(&host).1, docs_iso);
            assert_rendered_modified(&host, &docs_iso);

            set_live_format(&mut host, DateFormat::Long);
            let docs_long = modified_date_for_seconds(docs_seconds, DateDisplay::Full);
            assert_ne!(docs_long, docs_iso);
            assert_eq!(single_modified(&host).1, docs_long);
            assert_rendered_modified(&host, &docs_long);

            // 3. Closed dialog reports no change on sync_date_format.
            press(&mut host, Key::Escape, Mods::default());
            set_date_format(DateFormat::Relative);
            assert!(
                !super::sync_date_format(host.app_mut()),
                "closed Properties dialog must not report a change on sync_date_format"
            );
        },
    );
}

#[test]
fn warning_icon_shows_hover_tooltip_without_duplicating_a11y_description() {
    use rune::accesskit::Role;

    struct RestorePermissions(std::path::PathBuf);
    impl Drop for RestorePermissions {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }

    fn assert_warning_a11y_and_tooltip(host: &mut Offscreen, warning_key: &str, expected: &str) {
        let node = host
            .runtime()
            .accessibility_tree()
            .nodes
            .into_iter()
            .find(|(_, n)| n.author_id() == Some(warning_key))
            .map(|(_, n)| {
                (
                    n.role(),
                    n.label().map(str::to_owned),
                    n.description().map(str::to_owned),
                )
            });
        assert_eq!(
            node,
            Some((Role::Image, Some(expected.to_owned()), None)),
            "{warning_key} must keep role=Image, name=message, and description=None"
        );

        let (x, y) = center_of(host, warning_key);
        host.runtime().pointer_move(x, y);
        host.runtime().frame(1.0 / 60.0);
        let delay = host.runtime().help_delay + 0.1;
        host.runtime().frame(delay);
        assert_eq!(
            host.runtime()
                .help_tooltip()
                .map(|(text, _)| text.to_owned()),
            Some(expected.to_owned()),
            "hovering {warning_key} must show the warning explanation tooltip"
        );
    }

    hosted(
        MODULE,
        "warning_icon_shows_hover_tooltip_without_duplicating_a11y_description",
        |mut host| {
            let folder = fixture();
            let unreadable = folder.path().join("unreadable-dir");
            fs::create_dir(&unreadable).expect("unreadable-dir");
            fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).expect("chmod 000");
            let _restore = RestorePermissions(unreadable.clone());
            let running_as_root = fs::read_dir(&unreadable).is_ok();

            open_fixture(&mut host, folder.path());

            // 1. Single-folder Properties on an unreadable directory.
            let id = shell::id_of(host.app(), &Location::local(&unreadable));
            assert_eq!(run_on(&mut host, On::Row((0, id))), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().properties.dialog, Some(Dialog::Single(s)) if !s.spinning)
            }));
            if running_as_root {
                host.runtime().update(|app: &mut App, _| {
                    if let Some(Dialog::Single(single)) = app.properties.dialog.as_mut() {
                        single.warning = Some("Folder contents couldn't be read.".to_owned());
                    }
                });
                idle(&mut host);
            }
            let single_warning = match &host.app().properties.dialog {
                Some(Dialog::Single(single)) => single
                    .warning
                    .clone()
                    .expect("unreadable folder sets warning"),
                _ => panic!("expected Single Properties dialog"),
            };
            let single_key = format!("properties-{}-warning", host.app().properties.opened);
            assert_warning_a11y_and_tooltip(&mut host, &single_key, &single_warning);

            // 2. Selection Properties including the unreadable directory (multi-line warning).
            press(&mut host, Key::Escape, Mods::default());
            let both = host.app().browser().select_entries_by_name_at(
                0,
                &["unreadable-dir".to_owned(), "todo.txt".to_owned()],
            );
            assert!(both);
            while host.turn() {}
            assert_eq!(run_on(&mut host, On::Focus), Outcome::Ran);
            assert!(host.run_until(PATIENCE, |h| {
                matches!(&h.app().properties.dialog, Some(Dialog::Selection(s)) if !s.spinning)
            }));
            if running_as_root {
                host.runtime().update(|app: &mut App, _| {
                    if let Some(Dialog::Selection(selection)) = app.properties.dialog.as_mut() {
                        selection.warning = Some(
                            "Totals are incomplete.\nSome folders or entries couldn't be read."
                                .to_owned(),
                        );
                    }
                });
                idle(&mut host);
            }
            let selection_warning = match &host.app().properties.dialog {
                Some(Dialog::Selection(selection)) => selection
                    .warning
                    .clone()
                    .expect("selection with unreadable folder sets warning"),
                _ => panic!("expected Selection Properties dialog"),
            };
            let selection_key = format!(
                "properties-selection-{}-warning",
                host.app().properties.opened
            );
            assert_warning_a11y_and_tooltip(&mut host, &selection_key, &selection_warning);
        },
    );
}

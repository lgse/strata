// SPDX-License-Identifier: MIT

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rune::{Key, KeyEvent, Mods, Tx};
use strata_components::{
    media_player::MediaState,
    preview_drawer::{DocumentView, HostedPreview},
};
use strata_core::model::{EntryKind, FileEntry, Location, MetadataValue};
use strata_desktop::settings::Preferences;
use strata_fs::services::{
    MediaPreviewSize, MetadataUpdate, Preview, PreviewContent, PreviewRequestId, SandboxedMedia,
};
use strata_preview::{
    media::Header,
    sandbox::{
        MediaPreviewBackend,
        media::{Session, fixtures},
    },
    sandbox_helper,
};

use self::provider::{
    Recorded, install, listed_with, png, png_rgba, set_drawer_suspended, switch_theme,
};
use super::{load::live_highlight_waiter_count, panel_pressed, show_document_view, viewer::Viewer};
use crate::{
    App,
    commands::{On, Outcome, run},
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, fixture, send_key},
};

const MODULE: &str = "preview::tests";
const MP4: &str = "\0\0\0\u{18}ftypmp42\0\0\0\0";
const MP3: &str = "ID3\x03\0\0\0\0\0\0";
const GIF: &str = "GIF89a\x01\0\x01\0\0\0\0;";

const fn mods(ctrl: bool, cmd: bool, shift: bool, alt: bool) -> Mods {
    Mods {
        ctrl,
        cmd,
        shift,
        alt,
        logo: false,
    }
}

const CTRL: Mods = mods(true, false, false, false);
const CTRL_CMD: Mods = mods(true, true, false, false);
const SHIFT: Mods = mods(false, false, true, false);
const ALT: Mods = mods(false, false, false, true);
const CMD: Mods = mods(false, true, false, false);
const CTRL_ALT: Mods = mods(true, false, false, true);
const CTRL_SHIFT: Mods = mods(true, true, true, false);
const STEP_MODS: Mods = mods(true, false, true, true);

macro_rules! hosted_test {
    ($name:ident, |$h:ident| $body:block) => {
        #[test]
        fn $name() {
            let m = module_path!().strip_prefix("strata_app::").unwrap();
            crate::test_support::hosted(m, stringify!($name), |mut $h| $body);
        }
    };
}

mod chooser;
mod document_media_colors;
mod filter_listing;
mod focus_ring;
mod follow;
mod held_operation;
mod media;
mod media_audio_sync;
mod media_drag;
mod media_failure;
mod media_handoff;
mod media_keys;
mod media_poster;
mod media_promotion;
mod media_tenxer;
mod model;
mod pdf;
mod provider;
mod relative_date;
mod route;
mod text_polish;
mod unavailable_message;

fn listed(h: &mut Offscreen) -> tempfile::TempDir {
    listed_with(h, &[])
}

pub(super) fn set_prefs(h: &mut Offscreen, f: impl FnOnce(&mut Preferences) + 'static) {
    h.runtime()
        .update(move |a: &mut App, _| shell::saved(a).change(f));
    while h.turn() {}
}
fn disable_auto_preview(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, _| {
        shell::saved(a).change(|s| s.single_click_previews = false);
        a.columns.refresh_mirror_preferences(shell::preferences(a));
    });
    while h.turn() {}
}
fn disable_thumbnails_and_auto_preview(h: &mut Offscreen) {
    disable_auto_preview(h);
    h.runtime().update(|a: &mut App, _| {
        shell::saved(a).change(|s| s.show_thumbnails = false);
        let _ = a.window.thumbnails_mut().set_enabled(false);
    });
    while h.turn() {}
}

pub(super) fn press(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}
pub(super) fn key(h: &mut Offscreen, k: Key) {
    press(h, k, Mods::default());
}
pub(super) fn ch(h: &mut Offscreen, s: &str) {
    key(h, Key::Text(s.into()));
}
pub(super) fn esc(h: &mut Offscreen) {
    key(h, Key::Escape);
}
pub(super) fn space(h: &mut Offscreen) {
    ch(h, " ");
}
fn type_text(h: &mut Offscreen, text: &str) {
    for c in text.chars() {
        ch(h, &c.to_string());
    }
}
fn text_key(s: &str, mods: Mods) -> KeyEvent {
    KeyEvent {
        key: Key::Text(s.into()),
        mods,
    }
}

fn focus_view(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(a).unwrap().to_owned(), true)
    });
    while h.turn() {}
}
fn focus_key(h: &mut Offscreen, k: &str) {
    let k = k.to_owned();
    h.runtime().update(move |_, tx: &mut Tx| tx.focus(k, true));
    while h.turn() {}
}
fn switch_view(h: &mut Offscreen, mode: &'static str) {
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        shell::show_view(a, mode, tx);
    });
    while h.turn() {}
}
fn select(h: &mut Offscreen, loc: &Location) {
    let loc = loc.clone();
    h.runtime().update(move |a: &mut App, tx: &mut Tx| {
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, shell::id_of(a, &loc)), tx);
    });
    while h.turn() {}
}
fn run_cmd(h: &mut Offscreen, cmd: &'static str) {
    h.runtime()
        .update(move |a, tx| assert_eq!(run(a, cmd, On::Focus, tx), Outcome::Ran));
    while h.turn() {}
}
fn wait_until(h: &mut Offscreen, pred: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, pred));
    while h.turn() {}
}
fn wait_for_code_preview(h: &mut Offscreen) {
    wait_until(h, |h| matches!(h.app().preview.viewer, Viewer::Code(_)));
}
pub(super) fn focused_key(h: &Offscreen) -> Option<String> {
    h.elements()
        .into_iter()
        .find(|e| e.focused && !e.exiting)
        .and_then(|e| e.key)
}
fn tree_has_name(n: &serde_json::Value, w: &str) -> bool {
    n["name"].as_str() == Some(w)
        || n["children"]
            .as_array()
            .is_some_and(|c| c.iter().any(|x| tree_has_name(x, w)))
}
pub(super) fn has_element_key(h: &Offscreen, k: &str) -> bool {
    h.elements()
        .iter()
        .any(|e| !e.exiting && e.key.as_deref() == Some(k))
}
fn el_rect(h: &mut Offscreen, k: &str) -> [f32; 4] {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .unwrap()
        .rect
}
fn element_center(h: &mut Offscreen, k: &str) -> (f32, f32) {
    let [x, y, w, hh] = h
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(k))
        .unwrap()
        .visible;
    (x + w * 0.5, y + hh * 0.5)
}
fn click_at(h: &mut Offscreen, x: f32, y: f32) {
    h.runtime().pointer_move(x, y);
    h.runtime().pointer_down(x, y);
    h.turn();
    h.runtime().pointer_up(x, y);
    while h.turn() {}
}
fn click_key(h: &mut Offscreen, k: &str) {
    let (x, y) = element_center(h, k);
    click_at(h, x, y);
}
fn secondary_click_at(h: &mut Offscreen, x: f32, y: f32) {
    h.runtime().secondary_down(x, y);
    while h.turn() {}
    h.runtime().secondary_up(x, y);
    while h.turn() {}
}

fn show_rasterized(h: &mut Offscreen, ct: &str, png: Vec<u8>, source_size: Option<(u32, u32)>) {
    let ct = ct.to_owned();
    h.runtime().update(move |a, tx| {
        let (_, _, entry) = a.browser.focused_item().unwrap();
        a.preview.current = Some(entry.clone());
        a.preview.current_depth = Some(0);
        a.preview.enabled = true;
        a.preview.drawer.open(&a.look, tx);
        super::load::render_ready(
            a,
            Preview {
                request_id: PreviewRequestId(1),
                entry,
                content_type: ct,
                content: PreviewContent::Rasterized { png, source_size },
            },
            tx,
        );
    });
    while h.turn() {}
}

fn media_state(h: &Offscreen) -> Option<&MediaState> {
    match &h.app().preview.viewer {
        Viewer::Media(m) => Some(&m.state),
        _ => None,
    }
}
fn media_audio_levels(h: &Offscreen) -> Option<(f32, bool)> {
    match &h.app().preview.viewer {
        Viewer::Media(m) => m.audio_levels(),
        _ => None,
    }
}
fn wait_media(h: &mut Offscreen, done: impl Fn(&MediaState) -> bool, what: &str) {
    assert!(
        h.run_until(PATIENCE, |h| media_state(h).is_some_and(&done)),
        "media: {what}"
    );
}
fn make_stream(
    width: u32,
    height: u32,
    audio: bool,
    duration_us: u64,
    start_tick: u32,
) -> Result<Session, String> {
    fixtures::stream(Header {
        width,
        height,
        audio,
        duration_us,
        start_tick,
        raw_video: false,
    })
}
fn video_10s(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, false, 10_000_000, t)
}
fn audio_10s(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(0, 0, true, 10_000_000, t)
}
fn sandboxed_media(path: PathBuf, audio_only: bool) -> SandboxedMedia {
    SandboxedMedia {
        path,
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only,
    }
}
fn sandboxed(path: PathBuf, audio_only: bool) -> PreviewContent {
    PreviewContent::SandboxedMedia {
        media: sandboxed_media(path, audio_only),
    }
}

pub(super) fn file_entry(path: PathBuf) -> FileEntry {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("f")
        .to_owned();
    FileEntry {
        location: Location::local(path),
        thumbnail_path: None,
        native_name: name.clone().into(),
        display_name: name,
        kind: EntryKind::File,
        size: MetadataValue::Unknown,
        modified_unix_seconds: MetadataValue::Unknown,
        created_unix_seconds: MetadataValue::Unknown,
        recent_unix_seconds: MetadataValue::Unknown,
        recent_uri: None,
        mode: MetadataValue::Unknown,
        image_dimensions: MetadataValue::Unknown,
        child_count: MetadataValue::Unknown,
        duration_seconds: MetadataValue::Unknown,
        listable: MetadataValue::Unknown,
        is_hidden: false,
    }
}

fn set_probed(h: &mut Offscreen, known: &[&str], unavail: &[&str]) {
    let known: Vec<String> = known.iter().map(|&s| s.to_owned()).collect();
    let unavail: Vec<String> = unavail.iter().map(|&s| s.to_owned()).collect();
    h.runtime().update(move |a: &mut App, _| {
        let listed: Vec<_> = (0..).map_while(|i| a.browser.entry_at(0, i)).collect();
        for (pos, e) in listed.into_iter().enumerate() {
            let (dur, dims) = if known.iter().any(|n| n == &e.display_name) {
                (MetadataValue::Known(10), MetadataValue::Known((16, 16)))
            } else if unavail.iter().any(|n| n == &e.display_name) {
                (MetadataValue::Unavailable, MetadataValue::Unavailable)
            } else {
                continue;
            };
            a.browser.apply_thumbnail_metadata(
                0,
                pos,
                MetadataUpdate {
                    location: e.location,
                    size: MetadataValue::Unknown,
                    modified_unix_seconds: MetadataValue::Unknown,
                    created_unix_seconds: MetadataValue::Unknown,
                    mode: MetadataValue::Unknown,
                    image_dimensions: dims,
                    child_count: MetadataValue::Unknown,
                    duration_seconds: dur,
                    listable: MetadataValue::Unknown,
                },
            );
        }
    });
    while h.turn() {}
}

fn open_media(
    h: &mut Offscreen,
    files: &[(&str, &str)],
    name: &str,
    ct: &str,
) -> (Recorded, tempfile::TempDir) {
    let p = Recorded::default();
    install(h, &p);
    let dir = listed_with(h, files);
    set_probed(h, &["alpha.mp4", "beta.mp4"], &[]);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join(name)));
    focus_view(h);
    space(h);
    p.wait_for(h, 0);
    p.answer_as(0, ct, sandboxed(dir.path().join(name), false));
    (p, dir)
}
fn answer_media(h: &mut Offscreen, p: &Recorded, i: usize, name: &str, ct: &str, audio_only: bool) {
    p.wait_for(h, i);
    let e = p.request(i).entry;
    assert_eq!(e.display_name, name);
    p.answer_as(
        i,
        ct,
        sandboxed(
            e.location.native_path().map(Path::to_path_buf).unwrap(),
            audio_only,
        ),
    );
}
fn play_pause(h: &mut Offscreen) {
    send_key(h, text_key(" ", CTRL_ALT));
    h.turn();
}
fn dwell(h: &mut Offscreen, dur: Duration) {
    let end = Instant::now() + dur;
    while Instant::now() < end {
        h.turn();
    }
}

hosted_test!(
    preview_toggle_mirror_panel_command_placeholder_and_empty_slot_click,
    |h| {
        let dir = listed(&mut h);
        let (todo, archive) = (
            Location::local(dir.path().join("todo.txt")),
            Location::local(dir.path().join("archive")),
        );

        assert!(panel_pressed(h.app()));
        select(&mut h, &todo);
        wait_for_code_preview(&mut h);
        assert!(h.app().preview.enabled && h.app().preview.drawer.is_open());
        esc(&mut h);
        assert!(
            !h.app().preview.enabled
                && panel_pressed(h.app())
                && h.app().browser().selected_entries().len() == 1
        );

        disable_auto_preview(&mut h);
        let slot = el_rect(&mut h, "preview-slot");
        click_at(&mut h, slot[0] + slot[2] - 20.0, slot[1] + slot[3] / 2.0);
        assert!(h.app().browser().selected_entries().is_empty());

        run_cmd(&mut h, "preview-panel");
        assert!(!panel_pressed(h.app()) && !h.app().preview.reserve_columns);
        select(&mut h, &todo);
        run_cmd(&mut h, "preview-panel");
        wait_for_code_preview(&mut h);
        assert!(panel_pressed(h.app()) && h.app().preview.reserve_columns);

        select(&mut h, &archive);
        wait_until(&mut h, |h| h.app().preview.current.is_none());
        assert!(!h.app().preview.reserves_empty_preview(h.app()));
        switch_view(&mut h, "icons");
        select(&mut h, &archive);
        assert!(
            h.app().preview.reserves_empty_preview(h.app())
                && tree_has_name(&h.tree(), "No preview for this selection")
        );

        esc(&mut h);
        switch_view(&mut h, "list");
        assert!(!panel_pressed(h.app()));
        select(&mut h, &todo);
        focus_view(&mut h);
        space(&mut h);
        wait_for_code_preview(&mut h);
        assert!(panel_pressed(h.app()));
        esc(&mut h);
        assert!(!panel_pressed(h.app()));

        let row = todo.clone();
        h.runtime().update(move |a, tx| {
            assert_eq!(
                run(a, "preview", On::Row((0, shell::id_of(a, &row))), tx),
                Outcome::Ran
            )
        });
        wait_for_code_preview(&mut h);
        assert!(h.app().preview.enabled);
    }
);

hosted_test!(
    preview_keyboard_focus_entry_guards_indicator_and_wake_aliases,
    |h| {
        use strata_desktop::keys::{Binding, Key as Dk, Map, bindings::FOCUS_NEXT};

        let dir = listed(&mut h);
        disable_auto_preview(&mut h);
        let path = dir.path().join("todo.txt");
        let todo = Location::local(&path);
        let indicator =
            strata_components::columns::keys::indicator(&h.app().columns.list_keys()[0]);

        // Space + Right during load hands focus once viewer appears & hides column indicator.
        select(&mut h, &todo);
        focus_view(&mut h);
        send_key(&mut h, text_key(" ", Mods::default()));
        h.runtime().frame(1.0 / 60.0);
        send_key(
            &mut h,
            KeyEvent {
                key: Key::Right,
                mods: Mods::default(),
            },
        );
        h.runtime().frame(1.0 / 60.0);
        wait_for_code_preview(&mut h);
        assert!(
            focused_key(&h).as_deref() == Some("preview-code")
                && super::owns_focus(h.app())
                && !has_element_key(&h, &indicator)
        );

        // Guarded keys while focused inside preview.
        space(&mut h);
        key(&mut h, Key::Function(2));
        key(&mut h, Key::Delete);
        press(&mut h, Key::Delete, SHIFT);
        press(&mut h, Key::Text("d".into()), CTRL);
        h.run_until(Duration::from_millis(250), |_| false);
        assert!(
            h.app().preview.enabled
                && !h.app().rename.state.is_open()
                && path.exists()
                && !dir.path().join("todo (1).txt").exists()
        );
        assert!(!tree_has_name(&h.tree(), "Permanently delete 1 item?"));

        // Ctrl+L wakes & restores indicator; Tab and custom FOCUS_NEXT alias schedule wakes.
        send_key(&mut h, text_key("l", CTRL));
        h.runtime().frame(0.0);
        assert!(h.runtime().wake_deadline().is_some());
        h.runtime().frame(0.0);
        assert!(!super::owns_focus(h.app()) && has_element_key(&h, &indicator));

        set_prefs(&mut h, |s| {
            s.keymap.set_bindings(
                Map::Default,
                FOCUS_NEXT,
                vec![Binding::plain(Dk::Tab), Binding::ctrl(Dk::i)],
            )
        });
        for ev in [
            KeyEvent {
                key: Key::Tab,
                mods: Mods::default(),
            },
            text_key("i", CTRL),
        ] {
            focus_view(&mut h);
            send_key(&mut h, ev);
            h.runtime().frame(0.0);
            assert!(h.runtime().wake_deadline().is_some());
        }

        // Plain `i` inert outside 10xer; in 10xer toggles open & closes from inside; Right stays in Icons.
        esc(&mut h);
        set_prefs(&mut h, |s| s.type_to_search = false);
        ch(&mut h, "i");
        assert!(!h.app().preview.enabled && focused_key(&h).as_deref() == Some("columns"));
        set_prefs(&mut h, |s| s.tenxer_mode = true);
        ch(&mut h, "i");
        wait_for_code_preview(&mut h);
        key(&mut h, Key::Right);
        assert_eq!(focused_key(&h).as_deref(), Some("preview-code"));
        ch(&mut h, "i");
        assert!(!h.app().preview.enabled && focused_key(&h).as_deref() == Some("columns"));
        set_prefs(&mut h, |s| s.tenxer_mode = false);

        switch_view(&mut h, "icons");
        select(&mut h, &todo);
        focus_view(&mut h);
        space(&mut h);
        wait_for_code_preview(&mut h);
        key(&mut h, Key::Right);
        assert_eq!(focused_key(&h).as_deref(), Some("icons"));
    }
);

hosted_test!(document_sheet_scroll_reset_and_tenxer_scroll, |h| {
    let pad = "padding line\n".repeat(400);
    let (a, b) = (
        format!("first top\n{pad}first bottom needle\n"),
        format!("second top\n{pad}second bottom\n"),
    );
    let dir = listed_with(
        &mut h,
        &[
            (
                "notes.md",
                "# Heading\n\nBody.\n\n```rust\nlet x = 1;\n```\n",
            ),
            ("table.csv", "name,value\nalpha,1\n"),
            ("a.txt", &a),
            ("b.txt", &b),
        ],
    );
    disable_auto_preview(&mut h);

    select(&mut h, &Location::local(dir.path().join("notes.md")));
    focus_view(&mut h);
    space(&mut h);
    wait_until(&mut h, |h| {
        matches!(h.app().preview.viewer, Viewer::Document(_))
    });
    assert!(tree_has_name(&h.tree(), "View source") && has_element_key(&h, "preview-document"));
    h.runtime()
        .update(|a, tx| show_document_view(a, DocumentView::Source, tx));
    while h.turn() {}
    assert!(tree_has_name(&h.tree(), "View rendered") && has_element_key(&h, "preview-code"));
    h.runtime()
        .update(|a, tx| show_document_view(a, DocumentView::Rendered, tx));
    while h.turn() {}
    assert!(tree_has_name(&h.tree(), "View source"));

    select(&mut h, &Location::local(dir.path().join("table.csv")));
    wait_until(&mut h, |h| h.app().preview.viewer.is_sheet());
    focus_view(&mut h);
    key(&mut h, Key::Right);
    assert!(
        has_element_key(&h, "preview-sheet") && focused_key(&h).as_deref() == Some("preview-sheet")
    );

    select(&mut h, &Location::local(dir.path().join("a.txt")));
    wait_for_code_preview(&mut h);
    h.runtime().update(|a, tx| {
        a.preview.drawer.start_find("needle");
        a.preview.viewer.find("needle");
        tx.wake_after(Duration::ZERO);
    });
    while h.turn() {}
    assert!(tree_has_name(&h.tree(), "first bottom needle"));
    select(&mut h, &Location::local(dir.path().join("b.txt")));
    wait_until(&mut h, |h| tree_has_name(&h.tree(), "second top"));

    set_prefs(&mut h, |s| s.tenxer_mode = true);
    focus_view(&mut h);
    let offset = |h: &Offscreen| h.app().preview.viewer.code_state().unwrap().scroll_offset();
    for _ in 0..3 {
        press(&mut h, Key::Text("J".into()), SHIFT);
    }
    let down = offset(&h);
    press(&mut h, Key::Text("K".into()), SHIFT);
    assert!(
        down > 0.0 && offset(&h) < down && focused_key(&h).as_deref() == Some(crate::columns::VIEW)
    );

    ch(&mut h, "l");
    assert_ne!(focused_key(&h).as_deref(), Some(crate::columns::VIEW));
    ch(&mut h, "g");
    ch(&mut h, "g");
    wait_until(&mut h, |h| offset(h) == 0.0);
});

hosted_test!(image_preview_dimensions_keys_and_blank_slot_marquee, |h| {
    let dir = fixture();
    let p = dir.path().join("wide.png");
    std::fs::write(&p, png_rgba(2400, 200, [64, 140, 220, 255])).unwrap();
    h.app().open(Location::local(dir.path()));
    wait_until(&mut h, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    });
    disable_auto_preview(&mut h);

    // Downscaled PNG helper roundtrip reports source dimensions in caption and a11y description.
    let out_dir = tempfile::tempdir().unwrap();
    let out = out_dir.path().join("result.png");
    let args = [
        "preview-image".into(),
        p.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
        "0".into(),
        "software".into(),
    ];
    sandbox_helper::run(&args).unwrap();
    let bytes = std::fs::read(&out).unwrap();
    let src = std::fs::read_to_string(out_dir.path().join("result.meta"))
        .ok()
        .and_then(|t| {
            let mut it = t.split_whitespace().filter_map(|s| s.parse::<u32>().ok());
            Some((it.next()?, it.next()?))
        });
    assert_eq!(
        strata_preview::sandbox::png_dimensions(&bytes),
        Some((800, 67))
    );
    select(&mut h, &Location::local(&p));
    focus_view(&mut h);
    show_rasterized(&mut h, "image/png", bytes, src);
    let cap = h
        .runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("preview-image-dimensions"))
        .and_then(|e| e.text);
    let a11y = h
        .runtime()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| {
            n.role() == rune::accesskit::Role::Image
                && n.author_id() == Some("preview-image-picture")
        })
        .and_then(|(_, n)| n.description().map(str::to_owned));
    assert_eq!(
        (cap.as_deref(), a11y.as_deref()),
        (Some("2400 × 200"), Some("2400 × 200"))
    );

    // Right/Left focus image; plain click in blank slot keeps focus; drag marquee returns to columns.
    key(&mut h, Key::Right);
    assert_eq!(focused_key(&h).as_deref(), Some("preview-image-picture"));
    key(&mut h, Key::Left);
    assert_eq!(focused_key(&h).as_deref(), Some("columns"));
    key(&mut h, Key::Right);
    let slot = el_rect(&mut h, "preview-slot");
    let (x, y) = (slot[0] + slot[2] - 24.0, slot[1] + slot[3] - 24.0);
    click_at(&mut h, x, y);
    assert_eq!(focused_key(&h).as_deref(), Some("preview-image-picture"));
    h.runtime().pointer_down(x, y);
    h.turn();
    h.runtime().pointer_move(x - 64.0, y);
    while h.turn() {}
    assert_eq!(focused_key(&h).as_deref(), Some("columns"));
    h.runtime().pointer_up(x - 64.0, y);
    while h.turn() {}
});

hosted_test!(
    columns_header_buttons_stay_unfocused_across_tenxer_toggle,
    |h| {
        let dir = listed(&mut h);
        select(&mut h, &Location::local(dir.path().join("archive")));
        focus_view(&mut h);
        key(&mut h, Key::Right);
        wait_until(&mut h, |h| {
            h.app().browser().column_entry_counts(1).is_some()
        });
        let close_key = strata_components::columns::keys::close(&h.app().columns.list_keys()[1]);
        let keys = [
            "columns-refresh-1",
            "columns-sort-direction-1",
            "columns-sort-1",
            "columns-filter-1",
            close_key.as_str(),
        ];

        h.runtime().update(|a, tx| {
            tx.focus(crate::columns::VIEW, true);
            shell::saved(a).change(|s| s.tenxer_mode = true);
        });
        while h.turn() {}
        assert!(keys.iter().all(|k| !has_element_key(&h, k)));

        h.runtime().update(|a, tx| {
            shell::saved(a).change(|s| s.tenxer_mode = false);
            tx.focus(crate::columns::VIEW, true);
        });
        while h.turn() {}
        let els = h.runtime().elements();
        assert!(keys.iter().all(|k| els.iter().any(|e| !e.exiting
            && e.key.as_deref() == Some(*k)
            && e.focusable
            && !e.focused
            && !e.focus_visible)));
        key(&mut h, Key::Tab);
        assert!(
            focused_key(&h)
                .as_deref()
                .is_some_and(|k| !keys.contains(&k))
        );
    }
);

#[test]
fn dropping_host_releases_highlight_waiters() {
    let before = live_highlight_waiter_count();
    crate::test_support::hosted(
        MODULE,
        "dropping_host_releases_highlight_waiters",
        |mut h| {
            let dir = listed(&mut h);
            select(&mut h, &Location::local(dir.path().join("todo.txt")));
            wait_for_code_preview(&mut h);
            assert!(live_highlight_waiter_count() > before);
        },
    );
    assert_eq!(live_highlight_waiter_count(), before);
}

hosted_test!(
    find_keys_in_matches_preview_catalog_for_default_and_tenxer,
    |h| {
        use strata_desktop::keys::{Binding, Key as Dk, Map, bindings::FIND_IN_PREVIEW};
        let (def, tenx) = (
            super::keys::find_keys_in(false),
            super::keys::find_keys_in(true),
        );
        for (ev, ed, et) in [
            (text_key("f", CTRL), true, false),
            (text_key("/", Mods::default()), false, true),
            (text_key("/", SHIFT), false, true),
            (text_key("/", CTRL), false, false),
        ] {
            assert_eq!((def(&ev), tenx(&ev)), (ed, et));
        }
        set_prefs(&mut h, |s| {
            for m in [Map::Default, Map::Tenxer] {
                s.keymap
                    .set_bindings(m, FIND_IN_PREVIEW, vec![Binding::ctrl(Dk::g)]);
            }
        });
        let g = text_key("g", CTRL);
        assert!(
            def(&g)
                && !def(&text_key("f", CTRL))
                && tenx(&g)
                && !tenx(&text_key("/", Mods::default()))
        );
    }
);

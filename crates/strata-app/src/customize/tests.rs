// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Color, Key, KeyEvent, Mods, Tx};
use strata_components::{
    contract::{EntryId, EntrySource, OwnedGlyph},
    controls::{
        color_picker::Srgba,
        icon_picker::{Choice, IconPickerState, Page, drawn_text},
    },
    sidebar::RowIcon,
    thumbnails::GLYPH,
};
use strata_core::model::{FolderColor, FolderColorValue, Location};
use strata_desktop::keys::{Binding, Key as CatalogKey};

use super::{customizing, emoji};
use crate::{
    App,
    commands::{self, On, Outcome, Situation},
    host::offscreen::Offscreen,
    shell,
    slots::color_of,
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "customize::tests";

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    }
}

fn rect_of(h: &mut Offscreen, key: &str) -> [f32; 4] {
    wait(h, |h| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(key))
    });
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap()
        .visible
}

fn click(h: &mut Offscreen, key: &str) {
    let [x, y, w, hh] = rect_of(h, key);
    let (cx, cy) = (x + w / 2.0, y + hh / 2.0);
    h.runtime().pointer_move(cx, cy);
    h.runtime().pointer_down(cx, cy);
    h.turn();
    h.runtime().pointer_up(cx, cy);
    idle(h);
}

fn tap(h: &mut Offscreen, key: &str) {
    let [x, y, w, hh] = rect_of(h, key);
    let (cx, cy) = (x + w / 2.0, y + hh / 2.0);
    h.runtime().pointer_move(cx, cy);
    h.runtime().pointer_down(cx, cy);
    h.runtime().pointer_up(cx, cy);
    idle(h);
}

fn press(h: &mut Offscreen, key: Key, mods: Mods) {
    send_key(h, KeyEvent { key, mods });
    while h.turn() {}
}

fn type_hex(h: &mut Offscreen, value: &str) {
    click(h, "customize-chooser-add");
    click(h, "customize-chooser-hex");
    press(h, Key::Command('a'), ctrl());
    press(h, Key::Text(value.to_owned()), Mods::default());
}

fn saved(h: &Offscreen, path: &Path) -> (Option<FolderColorValue>, Option<String>) {
    let p = shell::preferences(h.app());
    (p.item_color(path), p.item_icon(path).map(str::to_owned))
}

fn open_customize(h: &mut Offscreen, place: Location) {
    h.runtime()
        .update(|a: &mut App, tx: &mut Tx| _ = commands::run(a, "customize", On::Place(place), tx));
    idle(h);
}

fn a11y_disabled(h: &mut Offscreen, key: &str) -> bool {
    h.runtime()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some(key))
        .unwrap()
        .1
        .is_disabled()
}

fn focused_key(h: &mut Offscreen) -> Option<String> {
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.focused)
        .and_then(|e| e.key)
}

fn entry_worn(source: &dyn EntrySource, id: EntryId) -> (Option<Color>, Option<OwnedGlyph>, bool) {
    let e = source.entry(source.index_of(id).unwrap());
    (
        e.color,
        e.glyph.map(OwnedGlyph::from),
        e.thumbnail.is_some(),
    )
}

fn select_row(h: &mut Offscreen, depth: usize, loc: &Location) {
    let loc = loc.clone();
    h.runtime().update(move |a: &mut App, tx| {
        let id = shell::id_of(a, &loc);
        (shell::shown_view(a).unwrap().rows.select_only)(a, (depth, id), tx);
    });
    idle(h);
}

fn header_glyph_color(h: &mut Offscreen, opened: u64) -> Option<Color> {
    let needle = format!("/customize-custom-{opened}-dialog/");
    h.runtime()
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.path.contains(&needle) && e.key.as_deref() == Some(GLYPH))
        .and_then(|e| e.text_color)
}

fn down_alias_active(h: &mut Offscreen) -> bool {
    let mut matched = false;
    h.runtime().update(|a: &mut App, tx: &mut Tx| {
        let ev = KeyEvent {
            key: Key::Text("j".into()),
            mods: Mods::default(),
        };
        matched =
            commands::read(a, &ev, &Situation::of(a, tx), tx).is(Binding::plain(CatalogKey::Down));
    });
    matched
}

#[test]
fn customize_dialog_choices_emoji_custom_color_and_tenxer_typing() {
    run(
        "customize_dialog_choices_emoji_custom_color_and_tenxer_typing",
        |mut host| {
            let folder = fixture();
            let (target, docs) = (
                folder.path().join("pictures"),
                folder.path().join("documents"),
            );
            host.runtime()
                .update(|a, _| shell::saved(a).change(|s| s.tenxer_mode = true));
            open_customize(&mut host, Location::local(&target));

            // Uncustomized: Clear disabled, focus starts & stays on Done.
            assert!(host.app().customize.open && a11y_disabled(&mut host, "customize-1-secondary"));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("customize-1-primary")
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("customize-1-primary")
            );

            // Preset color + icon enables Clear; keyboard Left + Enter clears both and refocuses Done.
            click(&mut host, "customize-color-red");
            click(&mut host, "customize-icon-2");
            assert!(!a11y_disabled(&mut host, "customize-1-secondary"));
            assert_eq!(
                saved(&host, &target),
                (
                    Some(FolderColorValue::Preset(FolderColor::Red)),
                    Some("strata-file-code".into())
                )
            );
            host.runtime()
                .update(|_, tx| tx.focus("customize-1-primary", true));
            idle(&mut host);
            press(&mut host, Key::Left, Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert!(
                saved(&host, &target) == (None, None)
                    && a11y_disabled(&mut host, "customize-1-secondary")
                    && focused_key(&mut host).as_deref() == Some("customize-1-primary")
            );

            // Emoji picker: 10xer typing gate, search + Enter saves, Recent/current tracked, layered Escape closes popover only.
            click(&mut host, "customize-emoji-button");
            assert!(host.app().customize.emoji.field_focused() && !down_alias_active(&mut host));
            press(&mut host, Key::Down, Mods::default());
            assert!(down_alias_active(&mut host));
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().customize.emoji.is_open() && host.app().customize.open);

            click(&mut host, "customize-emoji-button");
            press(&mut host, Key::Text("astronaut".into()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            let astro = Choice::emoji("🧑\u{200d}🚀");
            assert_eq!(
                saved(&host, &target).1.as_deref(),
                Some("emoji:🧑\u{200d}🚀")
            );
            click(&mut host, "customize-emoji-button");
            assert_eq!(
                (
                    host.app().customize.emoji.picker_page(),
                    host.app().customize.emoji.current()
                ),
                (Page::Recent, Some(&astro))
            );
            assert!(!drawn_text(&astro).is_empty());
            press(&mut host, Key::Escape, Mods::default());

            // Custom color: live header recoloring on hex, 10xer gate, Cancel discards, tap-Apply commits without blur, re-entry switches target.
            click(&mut host, "customize-color-custom");
            assert!(down_alias_active(&mut host));
            type_hex(&mut host, "#ff8800");
            assert!(!down_alias_active(&mut host));
            assert_eq!(
                header_glyph_color(&mut host, 1),
                Some(Srgba::rgb(0xff, 0x88, 0x00).to_color())
            );
            assert_eq!(saved(&host, &target).0, None);
            click(&mut host, "customize-custom-1-secondary");
            assert!(!host.app().customize.custom.is_open() && saved(&host, &target).0.is_none());

            click(&mut host, "customize-color-custom");
            type_hex(&mut host, "#1122cc");
            tap(&mut host, "customize-custom-2-primary");
            assert_eq!(
                saved(&host, &target).0,
                Some(FolderColorValue::Custom("#1122cc".into()))
            );

            click(&mut host, "customize-color-custom");
            open_customize(&mut host, Location::local(&docs));
            assert!(
                !host.app().customize.custom.is_open()
                    && customizing(host.app()) == Some(docs.as_path())
            );
        },
    );
}

#[test]
fn emoji_picker_translates_chrome_and_categories_while_keeping_english_search() {
    for locale in rust_i18n::available_locales!() {
        let w = emoji::words_for(&locale);
        assert!(
            ![&w.grid, &w.popover, &w.tabs, &w.recent, &w.current]
                .iter()
                .any(|s| s.is_empty()),
            "{locale}"
        );
        assert_eq!(emoji::source_for(&locale).categories().len(), 9, "{locale}");
    }
    let fr = emoji::words_for("fr");
    assert_eq!(
        (fr.popover.as_str(), fr.recent.as_str()),
        ("Choisir un émoji", "Utilisés récemment")
    );
    let mut picker = IconPickerState::new(emoji::source_for("fr"));
    picker.set_query("smile");
    assert!(picker.results().is_some_and(|n| n > 0));
}

#[test]
fn customizations_reach_rows_filter_hits_switched_views_hidden_tabs_and_sidebar() {
    run(
        "customizations_reach_rows_filter_hits_switched_views_hidden_tabs_and_sidebar",
        |mut host| {
            let folder = fixture();
            let shot = folder.path().join("shot.png");
            std::fs::write(&shot, b"png").unwrap();
            let (pictures, photo, root) = (
                folder.path().join("pictures"),
                folder.path().join("pictures/photo.txt"),
                Location::local(folder.path()),
            );

            host.app().open(root.clone());
            wait(&mut host, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            idle(&mut host);
            let first_tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(|a, tx| {
                shell::tabs::open(a, Some(root), 1, tx);
            });
            wait(&mut host, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            idle(&mut host);

            // Sidebar place customization.
            let home = host.app().sidebar.first_place_location();
            open_customize(&mut host, home);
            click(&mut host, "customize-color-red");
            click(&mut host, "customize-icon-6");
            let red = color_of(&FolderColorValue::Preset(FolderColor::Red));
            assert_eq!(
                (
                    host.app().sidebar.places()[0].tint,
                    &host.app().sidebar.places()[0].icon
                ),
                (red, &RowIcon::Catalog("strata-terminal".into()))
            );

            // File row: color keeps thumbnail, custom icon suppresses thumbnail; folder row gets emoji.
            let shot_id = shell::id_of(host.app(), &Location::local(&shot));
            assert_eq!(
                entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
                (None, None, true)
            );
            host.runtime()
                .update(|a, tx| _ = commands::run(a, "customize", On::Row((0, shot_id)), tx));
            idle(&mut host);
            click(&mut host, "customize-color-blue");
            let blue = color_of(&FolderColorValue::Preset(FolderColor::Blue));
            assert_eq!(
                entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
                (blue, None, true)
            );
            click(&mut host, "customize-icon-2");
            let code_icon = Some(OwnedGlyph::Icon("strata-file-code".into()));
            assert_eq!(
                entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
                (blue, code_icon.clone(), false)
            );

            let pic_id = shell::id_of(host.app(), &Location::local(&pictures));
            host.runtime()
                .update(|a, tx| _ = commands::run(a, "customize", On::Row((0, pic_id)), tx));
            idle(&mut host);
            click(&mut host, "customize-color-green");
            click(&mut host, "customize-emoji-button");
            press(&mut host, Key::Text("astronaut".into()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            press(&mut host, Key::Escape, Mods::default());
            let green = color_of(&FolderColorValue::Preset(FolderColor::Green));
            let astro = Some(OwnedGlyph::Emoji("🧑\u{200d}🚀".into()));

            // Propagates to List, Icons, Filter hits (with Clear restoring thumbnail + nested hit), and hidden tab.
            host.runtime()
                .update(|a, tx| assert!(shell::show_view(a, "list", tx)));
            idle(&mut host);
            assert_eq!(
                entry_worn(host.app().list.source(), pic_id),
                (green, astro.clone(), false)
            );
            host.runtime()
                .update(|a, tx| assert!(shell::show_view(a, "icons", tx)));
            idle(&mut host);
            assert_eq!(
                entry_worn(host.app().icons.source(), pic_id),
                (green, astro.clone(), false)
            );

            host.runtime().update(|a, tx| {
                assert_eq!(commands::run(a, "filter", On::Focus, tx), Outcome::Ran)
            });
            idle(&mut host);
            press(&mut host, Key::Text("shot".into()), Mods::default());
            wait(&mut host, |h| {
                crate::filter::targets::at(h.app(), 0, shot_id).is_some()
            });
            assert_eq!(
                entry_worn(host.app().filter.pane.source(), shot_id),
                (blue, code_icon, false)
            );
            host.runtime()
                .update(|a, tx| _ = commands::run(a, "customize", On::Row((0, shot_id)), tx));
            idle(&mut host);
            let clear = format!("customize-{}-secondary", host.app().customize.opened);
            click(&mut host, &clear);
            assert_eq!(
                entry_worn(host.app().filter.pane.source(), shot_id),
                (None, None, true)
            );
            press(&mut host, Key::Escape, Mods::default());

            press(&mut host, Key::Command('a'), ctrl());
            press(&mut host, Key::Text("photo".into()), Mods::default());
            let photo_id = shell::id_of(host.app(), &Location::local(&photo));
            wait(&mut host, |h| {
                crate::filter::targets::at(h.app(), 0, photo_id).is_some()
            });
            host.runtime().update(|a, tx| {
                assert_eq!(
                    commands::run(a, "customize", On::Row((0, photo_id)), tx),
                    Outcome::Ran
                )
            });
            idle(&mut host);
            assert_eq!(customizing(host.app()), Some(photo.as_path()));
            press(&mut host, Key::Escape, Mods::default());

            host.runtime()
                .update(|a, tx| assert!(shell::tabs::show(a, first_tab, tx)));
            idle(&mut host);
            assert_eq!(
                entry_worn(host.app().columns.listing(0).unwrap(), pic_id),
                (green, astro, false)
            );
        },
    );
}

#[test]
fn customizations_follow_rename_move_trash_restore_and_delete() {
    run(
        "customizations_follow_rename_move_trash_restore_and_delete",
        |mut host| {
            let folder = fixture();
            let pictures = folder.path().join("pictures");
            std::fs::write(pictures.join("nested.txt"), b"note").unwrap();
            let root = Location::local(folder.path());

            host.app().open(root.clone());
            wait(&mut host, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            idle(&mut host);
            let first_tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(|a, tx| {
                shell::tabs::open(a, Some(root), 1, tx);
            });
            wait(&mut host, |h| {
                h.app().browser().column_entry_counts(0).is_some()
            });
            idle(&mut host);

            let (green, blue) = (
                FolderColorValue::Preset(FolderColor::Green),
                FolderColorValue::Preset(FolderColor::Blue),
            );
            let (p_buf, n_buf, g, b) = (
                pictures.clone(),
                pictures.join("nested.txt"),
                green.clone(),
                blue.clone(),
            );
            host.runtime().update(move |a, _| {
                shell::change_customization(a, |s| {
                    s.set_item_colors(std::slice::from_ref(&p_buf), Some(&g));
                    s.set_item_icon(&p_buf, Some("strata-file-code"));
                    s.set_item_colors(std::slice::from_ref(&n_buf), Some(&b));
                });
            });
            idle(&mut host);

            let wait_listed = |h: &mut Offscreen, path: &Path, gone: Option<&Path>| {
                wait(h, |h| {
                    let id = shell::id_of(h.app(), &Location::local(path));
                    path.exists()
                        && gone.is_none_or(|p| !p.exists())
                        && h.app()
                            .columns
                            .listing(0)
                            .is_some_and(|c| c.index_of(id).is_some())
                });
                idle(h);
            };

            // Rename carries parent & descendant customizations.
            select_row(&mut host, 0, &Location::local(&pictures));
            press(&mut host, Key::Function(2), Mods::default());
            wait(&mut host, |h| h.app().rename.state.is_open());
            press(&mut host, Key::Text("photos".into()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            let photos = folder.path().join("photos");
            wait_listed(&mut host, &photos, None);
            assert_eq!(
                (
                    saved(&host, &pictures),
                    saved(&host, &photos),
                    saved(&host, &photos.join("nested.txt"))
                ),
                (
                    (None, None),
                    (Some(green.clone()), Some("strata-file-code".into())),
                    (Some(blue.clone()), None)
                )
            );

            // Cut + Paste move carries parent & descendant customizations.
            select_row(&mut host, 0, &Location::local(&photos));
            press(&mut host, Key::Command('x'), ctrl());
            host.app()
                .open(Location::local(folder.path().join("archive")));
            wait(&mut host, |h| {
                h.app().browser().active_location().as_ref()
                    == Some(&Location::local(folder.path().join("archive")))
                    && h.app().browser().column_entry_counts(0).is_some()
            });
            idle(&mut host);
            press(&mut host, Key::Command('v'), ctrl());
            let moved = folder.path().join("archive/photos");
            wait_listed(&mut host, &moved, Some(&photos));
            assert_eq!(
                (
                    saved(&host, &photos),
                    saved(&host, &moved),
                    saved(&host, &moved.join("nested.txt"))
                ),
                (
                    (None, None),
                    (Some(green.clone()), Some("strata-file-code".into())),
                    (Some(blue.clone()), None)
                )
            );

            // Trash clears, Undo restores parent, descendant, and rendered row; Shift+Delete clears permanently.
            select_row(&mut host, 0, &Location::local(&moved));
            press(&mut host, Key::Delete, Mods::default());
            wait(&mut host, |_| !moved.exists());
            idle(&mut host);
            assert_eq!(saved(&host, &moved), (None, None));
            press(&mut host, Key::Command('z'), ctrl());
            wait_listed(&mut host, &moved, None);
            assert_eq!(
                (
                    saved(&host, &moved),
                    saved(&host, &moved.join("nested.txt"))
                ),
                (
                    (Some(green.clone()), Some("strata-file-code".into())),
                    (Some(blue), None)
                )
            );
            let mid = shell::id_of(host.app(), &Location::local(&moved));
            assert_eq!(
                entry_worn(host.app().columns.listing(0).unwrap(), mid),
                (
                    color_of(&green),
                    Some(OwnedGlyph::Icon("strata-file-code".into())),
                    false
                )
            );

            select_row(&mut host, 0, &Location::local(&moved));
            press(
                &mut host,
                Key::Delete,
                Mods {
                    shift: true,
                    ..Mods::default()
                },
            );
            wait(&mut host, |h| {
                h.elements()
                    .iter()
                    .any(|e| !e.exiting && matches!(e.role, "dialog" | "alert-dialog"))
            });
            press(&mut host, Key::Enter, Mods::default());
            wait(&mut host, |_| !moved.exists());
            idle(&mut host);
            assert_eq!(saved(&host, &moved), (None, None));
            host.runtime()
                .update(|a, tx| assert!(shell::tabs::show(a, first_tab, tx)));
        },
    );
}

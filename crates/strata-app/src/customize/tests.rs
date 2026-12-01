// SPDX-License-Identifier: MIT

use std::path::Path;

use rune::{Color, Key, KeyEvent, Mods, Tx};
use strata_components::{
    contract::{EntryId, EntryKind, EntrySource, OwnedGlyph},
    controls::{
        color_picker::Srgba,
        icon_picker::{Choice, IconPickerState, Page, drawn_text},
    },
    dialog::EntryIcon,
    sidebar::RowIcon,
    thumbnails::GLYPH,
};
use strata_core::model::{FolderColor, FolderColorValue, Location};
use strata_desktop::keys::{Binding, Key as CatalogKey};

use super::{custom, customizing, emoji};
use crate::{
    App,
    commands::{self, On, Outcome, Situation},
    host::offscreen::Offscreen,
    shell,
    slots::color_of,
    test_support::{PATIENCE, fixture, hosted, send_key, view::idle},
};

const MODULE: &str = "customize::tests";

fn center_of(host: &mut Offscreen, key: &str) -> (f32, f32) {
    let mounted = |host: &Offscreen| {
        host.elements()
            .iter()
            .any(|element| !element.exiting && element.key.as_deref() == Some(key))
    };
    assert!(host.run_until(PATIENCE, mounted), "{key} is mounted");
    let elements = host.runtime().elements();
    let element = elements
        .iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .expect("the element");
    let [x, y, w, h] = element.visible;
    (x + w / 2.0, y + h / 2.0)
}

/// Presses the element keyed `key` once it is mounted.
fn click(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.turn();
    host.runtime().pointer_up(x, y);
    idle(host);
}

/// Presses and releases `key` in one turn, as a tap burst or assistive activation does.
fn tap(host: &mut Offscreen, key: &str) {
    let (x, y) = center_of(host, key);
    host.runtime().pointer_move(x, y);
    host.runtime().pointer_down(x, y);
    host.runtime().pointer_up(x, y);
    idle(host);
}

fn press(host: &mut Offscreen, key: Key, mods: Mods) {
    send_key(host, KeyEvent { key, mods });
    while host.turn() {}
}

fn saved(host: &Offscreen, path: &Path) -> (Option<FolderColorValue>, Option<String>) {
    let preferences = shell::preferences(host.app());
    (
        preferences.item_color(path),
        preferences.item_icon(path).map(str::to_owned),
    )
}

#[test]
fn each_choice_is_saved_at_once_and_clear_forgets_them() {
    hosted(
        MODULE,
        "each_choice_is_saved_at_once_and_clear_forgets_them",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("pictures");
            let place = Location::local(&target);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);
            assert!(
                host.app().customize.open,
                "the sidebar row's command opens the dialog"
            );

            click(&mut host, "customize-color-red");
            click(&mut host, "customize-icon-2");
            let red = FolderColorValue::Preset(FolderColor::Red);
            assert_eq!(
                saved(&host, &target),
                (Some(red.clone()), Some("strata-file-code".to_owned()))
            );

            // The custom colour opens on the item's, and Apply saves it as a custom one.
            click(&mut host, "customize-color-custom");
            click(&mut host, "customize-custom-1-primary");
            assert_eq!(
                saved(&host, &target).0,
                Some(FolderColorValue::Custom(red.hex().to_owned()))
            );

            click(&mut host, "customize-1-secondary");
            assert_eq!(saved(&host, &target), (None, None));
        },
    );
}

#[test]
fn customize_on_a_subfolder_filter_hit_opens_that_result() {
    hosted(
        MODULE,
        "customize_on_a_subfolder_filter_hit_opens_that_result",
        |mut host| {
            let folder = fixture();
            host.app().open(Location::local(folder.path()));
            let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, listed), "the folder's listing");
            while host.turn() {}

            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                assert_eq!(commands::run(app, "filter", On::Focus, tx), Outcome::Ran);
            });
            idle(&mut host);
            press(&mut host, Key::Text("photo".to_owned()), Mods::default());

            let photo = folder.path().join("pictures/photo.txt");
            let id = shell::id_of(host.app(), &Location::local(&photo));
            let hit = |host: &Offscreen| crate::filter::targets::at(host.app(), 0, id).is_some();
            assert!(host.run_until(PATIENCE, hit), "subfolder filter hit");

            let mut outcome = None;
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                outcome = Some(commands::run(app, "customize", On::Row((0, id)), tx));
            });
            idle(&mut host);
            assert_eq!(outcome, Some(Outcome::Ran));
            assert_eq!(customizing(host.app()), Some(photo.as_path()));

            click(&mut host, "customize-color-blue");
            assert_eq!(
                saved(&host, &photo).0,
                Some(FolderColorValue::Preset(FolderColor::Blue))
            );
        },
    );
}

#[test]
fn apply_commits_typed_hex_without_an_intervening_blur_frame() {
    hosted(
        MODULE,
        "apply_commits_typed_hex_without_an_intervening_blur_frame",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("pictures");
            let other = folder.path().join("documents");
            let place = Location::local(&target);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);

            click(&mut host, "customize-color-custom");
            click(&mut host, "customize-picker-hex");
            let select_all = Mods {
                ctrl: true,
                cmd: true,
                ..Mods::default()
            };
            press(&mut host, Key::Command('a'), select_all);
            press(&mut host, Key::Text("#ff8800".to_owned()), Mods::default());
            assert!(host.app().customize.custom.field_focused());

            tap(&mut host, "customize-custom-1-primary");
            assert_eq!(
                saved(&host, &target).0,
                Some(FolderColorValue::Custom("#ff8800".to_owned()))
            );

            // Re-entering `customize` while the custom-colour dialog is open closes it.
            click(&mut host, "customize-color-custom");
            assert!(host.app().customize.custom.is_open());
            let other_place = Location::local(&other);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                commands::run(app, "customize", On::Place(other_place), tx);
            });
            idle(&mut host);
            assert!(!host.app().customize.custom.is_open());
            assert_eq!(customizing(host.app()), Some(other.as_path()));
        },
    );
}

#[test]
fn custom_color_reports_typing_only_while_its_hex_field_has_focus() {
    hosted(
        MODULE,
        "custom_color_reports_typing_only_while_its_hex_field_has_focus",
        |mut host| {
            let folder = fixture();
            let place = Location::local(folder.path().join("pictures"));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = true);
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);

            click(&mut host, "customize-color-custom");
            let down_alias = |host: &mut Offscreen| {
                let mut matched = false;
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    let event = KeyEvent {
                        key: Key::Text("j".to_owned()),
                        mods: Mods::default(),
                    };
                    let press = commands::read(app, &event, &Situation::of(app, tx), tx);
                    matched = press.is(Binding::plain(CatalogKey::Down));
                });
                matched
            };
            assert!(
                down_alias(&mut host),
                "the plane slider takes focus first, so 10xer's structural alias applies"
            );

            click(&mut host, "customize-picker-hex");
            assert!(
                !down_alias(&mut host),
                "while the hex field has focus, plain letters stay text"
            );
        },
    );
}

fn label_of(host: &mut Offscreen, key: &str) -> Option<String> {
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .and_then(|element| element.label)
}

#[test]
fn emoji_picker_saves_choice_tracks_recent_and_resets_with_icons_and_clear() {
    hosted(
        MODULE,
        "emoji_picker_saves_choice_tracks_recent_and_resets_with_icons_and_clear",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("pictures");
            let place = Location::local(&target);
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);
            assert_eq!(
                label_of(&mut host, "customize-emoji-button").as_deref(),
                Some("Choose Emoji…")
            );

            click(&mut host, "customize-emoji-button");
            assert!(host.app().customize.emoji.is_open());
            press(
                &mut host,
                Key::Text("astronaut".to_owned()),
                Mods::default(),
            );
            press(&mut host, Key::Enter, Mods::default());

            let astronaut = Choice::emoji("🧑\u{200d}🚀");
            let astronaut_label = format!("Emoji  {}", drawn_text(&astronaut));
            assert!(!host.app().customize.emoji.is_open());
            assert_eq!(
                saved(&host, &target).1.as_deref(),
                Some("emoji:🧑\u{200d}🚀")
            );
            assert_eq!(
                label_of(&mut host, "customize-emoji-button").as_deref(),
                Some(astronaut_label.as_str())
            );

            // Reopening starts on Recently used and keeps the saved emoji marked current.
            click(&mut host, "customize-emoji-button");
            assert_eq!(host.app().customize.emoji.picker_page(), Page::Recent);
            assert_eq!(host.app().customize.emoji.current(), Some(&astronaut));
            press(&mut host, Key::Escape, Mods::default());

            // Choosing a bundled icon or pressing Clear resets the emoji button and current mark.
            click(&mut host, "customize-icon-2");
            assert_eq!(saved(&host, &target).1.as_deref(), Some("strata-file-code"));
            assert_eq!(host.app().customize.emoji.current(), None);
            assert_eq!(
                label_of(&mut host, "customize-emoji-button").as_deref(),
                Some("Choose Emoji…")
            );

            click(&mut host, "customize-emoji-button");
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                saved(&host, &target).1.as_deref(),
                Some("emoji:🧑\u{200d}🚀")
            );
            click(&mut host, "customize-1-secondary");
            assert_eq!(saved(&host, &target), (None, None));
            assert_eq!(host.app().customize.emoji.current(), None);
        },
    );
}

#[test]
fn emoji_picker_escape_closes_only_popover_from_field_and_grid() {
    hosted(
        MODULE,
        "emoji_picker_escape_closes_only_popover_from_field_and_grid",
        |mut host| {
            let folder = fixture();
            let place = Location::local(folder.path().join("pictures"));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);

            click(&mut host, "customize-emoji-button");
            assert!(host.app().customize.emoji.field_focused());
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().customize.emoji.is_open());
            assert!(
                host.app().customize.open,
                "first Escape from search closes only the emoji popover"
            );

            click(&mut host, "customize-emoji-button");
            press(&mut host, Key::Down, Mods::default());
            assert!(!host.app().customize.emoji.field_focused());
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().customize.emoji.is_open());
            assert!(
                host.app().customize.open,
                "first Escape from the emoji grid closes only the popover"
            );

            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !host.app().customize.open,
                "second Escape closes the Customize dialog"
            );
        },
    );
}

#[test]
fn emoji_picker_reports_typing_only_while_search_field_has_focus() {
    hosted(
        MODULE,
        "emoji_picker_reports_typing_only_while_search_field_has_focus",
        |mut host| {
            let folder = fixture();
            let place = Location::local(folder.path().join("pictures"));
            host.runtime().update(|app: &mut App, tx: &mut Tx| {
                shell::saved(app).change(|settings| settings.tenxer_mode = true);
                commands::run(app, "customize", On::Place(place), tx);
            });
            idle(&mut host);

            let down_alias = |host: &mut Offscreen| {
                let mut matched = false;
                host.runtime().update(|app: &mut App, tx: &mut Tx| {
                    let event = KeyEvent {
                        key: Key::Text("j".to_owned()),
                        mods: Mods::default(),
                    };
                    let press = commands::read(app, &event, &Situation::of(app, tx), tx);
                    matched = press.is(Binding::plain(CatalogKey::Down));
                });
                matched
            };

            click(&mut host, "customize-emoji-button");
            assert!(
                !down_alias(&mut host),
                "the search field takes focus first, so plain letters type into search"
            );

            press(&mut host, Key::Down, Mods::default());
            assert!(
                down_alias(&mut host),
                "once Down moves focus to the emoji grid, 10xer's structural alias applies"
            );
        },
    );
}

#[test]
fn emoji_picker_translates_chrome_and_categories_while_keeping_english_search() {
    for locale in rust_i18n::available_locales!() {
        let words = emoji::words_for(&locale);
        assert!(!words.grid.is_empty(), "{locale}: grid");
        assert!(!words.popover.is_empty(), "{locale}: popover");
        assert!(!words.tabs.is_empty(), "{locale}: tabs");
        assert!(!words.recent.is_empty(), "{locale}: recent");
        assert!(!words.current.is_empty(), "{locale}: current");
        let source = emoji::source_for(&locale);
        assert_eq!(source.categories().len(), 9, "{locale}: categories");
    }

    let french_words = emoji::words_for("fr");
    assert_eq!(french_words.popover, "Choisir un émoji");
    assert_eq!(french_words.recent, "Utilisés récemment");
    let french_source = emoji::source_for("fr");
    assert_eq!(french_source.categories()[0].name, "Smileys et émotions");

    let mut picker = IconPickerState::new(french_source);
    picker.set_query("smile");
    assert!(
        picker.results().is_some_and(|count| count > 0),
        "English CLDR keywords still match under a non-English UI locale"
    );
}

fn entry_worn(source: &dyn EntrySource, id: EntryId) -> (Option<Color>, Option<OwnedGlyph>, bool) {
    let index = source.index_of(id).expect("the row is listed");
    let entry = source.entry(index);
    (
        entry.color,
        entry.glyph.map(OwnedGlyph::from),
        entry.thumbnail.is_some(),
    )
}

struct WornCase {
    first_tab: crate::slots::TabKey,
    shot_id: EntryId,
    pictures_id: EntryId,
    blue: Option<Color>,
    green: Option<Color>,
    red: Option<Color>,
    code_icon: Option<OwnedGlyph>,
    astro: Option<OwnedGlyph>,
}

#[test]
fn customizations_reach_rows_filter_hits_switched_views_hidden_tabs_and_sidebar() {
    hosted(
        MODULE,
        "customizations_reach_rows_filter_hits_switched_views_hidden_tabs_and_sidebar",
        |mut host| {
            let folder = fixture();
            let shot = folder.path().join("shot.png");
            std::fs::write(&shot, b"png").expect("image file");
            let pictures = folder.path().join("pictures");
            let root = Location::local(folder.path());

            host.app().open(root.clone());
            let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, listed), "first tab listed");
            idle(&mut host);

            let first_tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(|app, tx| {
                shell::tabs::open(app, Some(root), 1, tx);
            });
            assert!(host.run_until(PATIENCE, listed), "second tab listed");
            idle(&mut host);

            let red = customize_first_place(&mut host);
            let shot_id = shell::id_of(host.app(), &Location::local(&shot));
            let pictures_id = shell::id_of(host.app(), &Location::local(&pictures));
            let (blue, code_icon) = customize_shot_row(&mut host, shot_id);
            let (green, astro) = customize_pictures_row(&mut host, pictures_id);

            let case = WornCase {
                first_tab,
                shot_id,
                pictures_id,
                blue,
                green,
                red,
                code_icon,
                astro,
            };
            assert_switched_views(&mut host, &case);
            assert_filter_clear_and_hidden_tab(&mut host, &case);
        },
    );
}

fn customize_first_place(host: &mut Offscreen) -> Option<Color> {
    let home_location = host.app().sidebar.first_place_location();
    host.runtime().update(|app, tx| {
        commands::run(app, "customize", On::Place(home_location), tx);
    });
    idle(host);
    click(host, "customize-color-red");
    click(host, "customize-icon-6");
    let red = color_of(&FolderColorValue::Preset(FolderColor::Red));
    assert_eq!(host.app().sidebar.places()[0].tint, red);
    assert_eq!(
        host.app().sidebar.places()[0].icon,
        RowIcon::Catalog("strata-terminal".to_owned())
    );
    red
}

fn customize_shot_row(
    host: &mut Offscreen,
    shot_id: EntryId,
) -> (Option<Color>, Option<OwnedGlyph>) {
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
        (None, None, true)
    );
    host.runtime().update(|app, tx| {
        commands::run(app, "customize", On::Row((0, shot_id)), tx);
    });
    idle(host);
    click(host, "customize-color-blue");
    let blue = color_of(&FolderColorValue::Preset(FolderColor::Blue));
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
        (blue, None, true),
        "colour alone keeps a file's thumbnail"
    );
    click(host, "customize-icon-2");
    let code_icon = Some(OwnedGlyph::Icon("strata-file-code".into()));
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), shot_id),
        (blue, code_icon.clone(), false),
        "a custom icon suppresses a file's thumbnail"
    );
    (blue, code_icon)
}

fn customize_pictures_row(
    host: &mut Offscreen,
    pictures_id: EntryId,
) -> (Option<Color>, Option<OwnedGlyph>) {
    host.runtime().update(|app, tx| {
        commands::run(app, "customize", On::Row((0, pictures_id)), tx);
    });
    idle(host);
    click(host, "customize-color-green");
    click(host, "customize-emoji-button");
    press(host, Key::Text("astronaut".to_owned()), Mods::default());
    press(host, Key::Enter, Mods::default());
    press(host, Key::Escape, Mods::default());
    (
        color_of(&FolderColorValue::Preset(FolderColor::Green)),
        Some(OwnedGlyph::Emoji("🧑\u{200d}🚀".into())),
    )
}

fn assert_switched_views(host: &mut Offscreen, case: &WornCase) {
    for mode in ["icons", "list"] {
        host.runtime().update(|app, tx| {
            assert!(shell::show_view(app, mode, tx));
        });
        idle(host);
    }
    assert_eq!(
        entry_worn(host.app().list.source(), case.pictures_id),
        (case.green, case.astro.clone(), false)
    );
    assert_eq!(
        entry_worn(host.app().list.source(), case.shot_id),
        (case.blue, case.code_icon.clone(), false)
    );
    host.runtime().update(|app, tx| {
        assert!(shell::show_view(app, "icons", tx));
    });
    idle(host);
    assert_eq!(
        entry_worn(host.app().icons.source(), case.pictures_id),
        (case.green, case.astro.clone(), false)
    );
}

fn assert_filter_clear_and_hidden_tab(host: &mut Offscreen, case: &WornCase) {
    host.runtime().update(|app, tx| {
        assert_eq!(commands::run(app, "filter", On::Focus, tx), Outcome::Ran);
    });
    idle(host);
    press(host, Key::Text("shot".to_owned()), Mods::default());
    let shot_id = case.shot_id;
    let hit = |host: &Offscreen| crate::filter::targets::at(host.app(), 0, shot_id).is_some();
    assert!(host.run_until(PATIENCE, hit), "shot filter hit");
    assert_eq!(
        entry_worn(host.app().filter.pane.source(), shot_id),
        (case.blue, case.code_icon.clone(), false)
    );

    host.runtime().update(|app, tx| {
        commands::run(app, "customize", On::Row((0, shot_id)), tx);
    });
    idle(host);
    let clear_key = format!("customize-{}-secondary", host.app().customize.opened);
    click(host, &clear_key);
    assert_eq!(
        entry_worn(host.app().filter.pane.source(), shot_id),
        (None, None, true),
        "Clear restores the file's thumbnail across filter results and panes"
    );
    assert_eq!(
        entry_worn(host.app().icons.source(), shot_id),
        (None, None, true)
    );

    let first_tab = case.first_tab;
    host.runtime().update(|app, tx| {
        assert!(shell::tabs::show(app, first_tab, tx));
    });
    idle(host);
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), case.pictures_id),
        (case.green, case.astro.clone(), false)
    );
    assert_eq!(host.app().sidebar.places()[0].tint, case.red);
}

fn select_row(host: &mut Offscreen, depth: usize, location: &Location) {
    let location = location.clone();
    host.runtime().update(move |app: &mut App, tx| {
        let id = shell::id_of(app, &location);
        let view = shell::shown_view(app).expect("shown view");
        (view.rows.select_only)(app, (depth, id), tx);
    });
    idle(host);
}

#[test]
fn customizations_follow_rename_move_trash_restore_and_delete() {
    hosted(
        MODULE,
        "customizations_follow_rename_move_trash_restore_and_delete",
        |mut host| {
            let folder = fixture();
            let pictures = folder.path().join("pictures");
            std::fs::write(pictures.join("nested.txt"), b"note").expect("nested file");
            let root = Location::local(folder.path());

            host.app().open(root.clone());
            let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
            assert!(host.run_until(PATIENCE, listed), "first tab listed");
            idle(&mut host);

            let first_tab = shell::tabs::shown_tab(host.app());
            host.runtime().update(|app, tx| {
                shell::tabs::open(app, Some(root), 1, tx);
            });
            assert!(host.run_until(PATIENCE, listed), "second tab listed");
            idle(&mut host);

            let green = FolderColorValue::Preset(FolderColor::Green);
            let blue = FolderColorValue::Preset(FolderColor::Blue);
            let pictures_buf = pictures.clone();
            let nested_buf = pictures.join("nested.txt");
            host.runtime().update(move |app, _| {
                let g = green;
                let b = blue;
                shell::change_customization(app, |settings| {
                    settings.set_item_colors(std::slice::from_ref(&pictures_buf), Some(&g));
                    settings.set_item_icon(&pictures_buf, Some("strata-file-code"));
                    settings.set_item_colors(std::slice::from_ref(&nested_buf), Some(&b));
                });
            });
            idle(&mut host);

            let moved = rename_and_move_customized(&mut host, folder.path(), &pictures);
            trash_restore_and_delete_customized(&mut host, &moved, first_tab);
        },
    );
}

fn rename_and_move_customized(
    host: &mut Offscreen,
    root: &Path,
    pictures: &Path,
) -> std::path::PathBuf {
    let green = FolderColorValue::Preset(FolderColor::Green);
    let blue = FolderColorValue::Preset(FolderColor::Blue);
    let green_tint = color_of(&green);
    let code_icon = Some(OwnedGlyph::Icon("strata-file-code".into()));

    select_row(host, 0, &Location::local(pictures));
    press(host, Key::Function(2), Mods::default());
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
    press(host, Key::Text("photos".to_owned()), Mods::default());
    press(host, Key::Enter, Mods::default());

    let photos = root.join("photos");
    let listed_photos = |h: &Offscreen| {
        let id = shell::id_of(h.app(), &Location::local(&photos));
        photos.exists()
            && h.app()
                .columns
                .listing(0)
                .is_some_and(|col| col.index_of(id).is_some())
    };
    assert!(host.run_until(PATIENCE, listed_photos), "photos renamed");
    idle(host);
    assert_eq!(saved(host, pictures), (None, None));
    assert_eq!(
        saved(host, &photos),
        (Some(green.clone()), Some("strata-file-code".to_owned()))
    );
    assert_eq!(
        saved(host, &photos.join("nested.txt")),
        (Some(blue.clone()), None)
    );
    let photos_id = shell::id_of(host.app(), &Location::local(&photos));
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), photos_id),
        (green_tint, code_icon.clone(), false)
    );

    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    select_row(host, 0, &Location::local(&photos));
    press(host, Key::Command('x'), ctrl);
    host.app().open(Location::local(root.join("archive")));
    let in_archive = |h: &Offscreen| {
        h.app().browser().active_location().as_ref() == Some(&Location::local(root.join("archive")))
            && h.app().browser().column_entry_counts(0).is_some()
    };
    assert!(host.run_until(PATIENCE, in_archive), "opened archive");
    idle(host);
    press(host, Key::Command('v'), ctrl);

    let moved = root.join("archive/photos");
    let listed_moved = |h: &Offscreen| {
        let id = shell::id_of(h.app(), &Location::local(&moved));
        moved.exists()
            && !photos.exists()
            && h.app()
                .columns
                .listing(0)
                .is_some_and(|col| col.index_of(id).is_some())
    };
    assert!(
        host.run_until(PATIENCE, listed_moved),
        "photos moved into archive"
    );
    idle(host);
    assert_eq!(saved(host, &photos), (None, None));
    assert_eq!(
        saved(host, &moved),
        (Some(green), Some("strata-file-code".to_owned()))
    );
    assert_eq!(saved(host, &moved.join("nested.txt")), (Some(blue), None));
    let moved_id = shell::id_of(host.app(), &Location::local(&moved));
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), moved_id),
        (green_tint, code_icon, false)
    );
    moved
}

fn trash_restore_and_delete_customized(
    host: &mut Offscreen,
    moved: &Path,
    first_tab: crate::slots::TabKey,
) {
    let green = FolderColorValue::Preset(FolderColor::Green);
    let blue = FolderColorValue::Preset(FolderColor::Blue);
    let green_tint = color_of(&green);
    let code_icon = Some(OwnedGlyph::Icon("strata-file-code".into()));
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };

    select_row(host, 0, &Location::local(moved));
    press(host, Key::Delete, Mods::default());
    assert!(host.run_until(PATIENCE, |_| !moved.exists()), "trashed");
    idle(host);
    assert_eq!(saved(host, moved), (None, None));

    press(host, Key::Command('z'), ctrl);
    let restored = |h: &Offscreen| {
        let id = shell::id_of(h.app(), &Location::local(moved));
        moved.exists()
            && h.app()
                .columns
                .listing(0)
                .is_some_and(|col| col.index_of(id).is_some())
    };
    assert!(host.run_until(PATIENCE, restored), "restored from trash");
    idle(host);
    assert_eq!(
        saved(host, moved),
        (Some(green), Some("strata-file-code".to_owned()))
    );
    assert_eq!(saved(host, &moved.join("nested.txt")), (Some(blue), None));
    let moved_id = shell::id_of(host.app(), &Location::local(moved));
    assert_eq!(
        entry_worn(host.app().columns.listing(0).unwrap(), moved_id),
        (green_tint, code_icon, false)
    );

    // Permanent delete forgets without keeping anything to restore, and hidden tabs stay valid.
    select_row(host, 0, &Location::local(moved));
    press(
        host,
        Key::Delete,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    let dialog_open = |h: &Offscreen| {
        h.elements()
            .iter()
            .any(|e| !e.exiting && matches!(e.role, "dialog" | "alert-dialog"))
    };
    assert!(host.run_until(PATIENCE, dialog_open), "delete dialog");
    press(host, Key::Enter, Mods::default());
    assert!(
        host.run_until(PATIENCE, |_| !moved.exists()),
        "permanently deleted"
    );
    idle(host);
    assert_eq!(saved(host, moved), (None, None));

    host.runtime().update(|app, tx| {
        assert!(shell::tabs::show(app, first_tab, tx));
    });
    idle(host);
    assert_eq!(saved(host, moved), (None, None));
}

fn a11y_disabled(host: &mut Offscreen, key: &str) -> bool {
    host.runtime()
        .accessibility_tree()
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some(key))
        .unwrap_or_else(|| panic!("missing a11y node for {key}"))
        .1
        .is_disabled()
}

fn focused_key(host: &mut Offscreen) -> Option<String> {
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.focused)
        .and_then(|element| element.key)
}

fn open_customize(host: &mut Offscreen, place: Location) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        commands::run(app, "customize", On::Place(place), tx);
    });
    idle(host);
}

fn assert_cleared_to_done(host: &mut Offscreen, target: &Path) {
    assert_eq!(saved(host, target), (None, None));
    assert!(
        a11y_disabled(host, "customize-1-secondary"),
        "Clear disables again once customizations are cleared"
    );
    assert_eq!(
        focused_key(host).as_deref(),
        Some("customize-1-primary"),
        "focus moves to Done after Clear disables itself"
    );
}

#[test]
fn clear_button_tracks_customization_state_and_moves_focus_when_disabled() {
    hosted(
        MODULE,
        "clear_button_tracks_customization_state_and_moves_focus_when_disabled",
        |mut host| {
            let folder = fixture();
            let target = folder.path().join("pictures");
            let place = Location::local(&target);

            // Uncustomized item: Clear starts disabled, and Left from Done stays on Done.
            open_customize(&mut host, place.clone());
            assert!(a11y_disabled(&mut host, "customize-1-secondary"));
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("customize-1-primary")
            );
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("customize-1-primary")
            );

            // Picking a color enables Clear; toggling the active color back off disables it.
            click(&mut host, "customize-color-red");
            assert!(!a11y_disabled(&mut host, "customize-1-secondary"));
            click(&mut host, "customize-color-red");
            assert_eq!(saved(&host, &target), (None, None));
            assert!(a11y_disabled(&mut host, "customize-1-secondary"));

            // Picking an icon enables Clear; keyboard Left + Enter clears and moves focus to Done.
            click(&mut host, "customize-icon-2");
            assert!(!a11y_disabled(&mut host, "customize-1-secondary"));
            host.runtime()
                .update(|_, tx| tx.focus("customize-1-primary", true));
            idle(&mut host);
            press(&mut host, Key::Left, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some("customize-1-secondary")
            );
            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert_cleared_to_done(&mut host, &target);

            // Picking an emoji enables Clear; clicking Clear disables it and keeps valid focus.
            click(&mut host, "customize-emoji-button");
            press(
                &mut host,
                Key::Text("astronaut".to_owned()),
                Mods::default(),
            );
            press(&mut host, Key::Enter, Mods::default());
            idle(&mut host);
            assert!(!a11y_disabled(&mut host, "customize-1-secondary"));
            click(&mut host, "customize-1-secondary");
            assert_cleared_to_done(&mut host, &target);

            // Reopening on an already-customized item starts with Clear enabled.
            click(&mut host, "customize-color-blue");
            press(&mut host, Key::Escape, Mods::default());
            idle(&mut host);
            open_customize(&mut host, place);
            assert!(!a11y_disabled(&mut host, "customize-2-secondary"));
        },
    );
}

fn rect_of(host: &mut Offscreen, key: &str) -> [f32; 4] {
    let mounted = |host: &Offscreen| {
        host.elements()
            .iter()
            .any(|element| !element.exiting && element.key.as_deref() == Some(key))
    };
    assert!(host.run_until(PATIENCE, mounted), "{key} is mounted");
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| !element.exiting && element.key.as_deref() == Some(key))
        .expect("the element")
        .visible
}

fn drag_in(host: &mut Offscreen, key: &str, from: (f32, f32), to: (f32, f32)) {
    let [x, y, w, h] = rect_of(host, key);
    let (x0, y0) = (x + w * from.0, y + h * from.1);
    let (x1, y1) = (x + w * to.0, y + h * to.1);
    host.runtime().pointer_move(x0, y0);
    host.runtime().pointer_down(x0, y0);
    host.turn();
    host.runtime().pointer_move(x1, y1);
    host.turn();
    host.runtime().pointer_up(x1, y1);
    idle(host);
}

fn type_hex(host: &mut Offscreen, value: &str) {
    click(host, "customize-picker-hex");
    let select_all = Mods {
        ctrl: true,
        cmd: true,
        ..Mods::default()
    };
    press(host, Key::Command('a'), select_all);
    press(host, Key::Text(value.to_owned()), Mods::default());
}

fn custom_header_glyph_color(host: &mut Offscreen, opened: u64) -> Option<Color> {
    let needle = format!("/customize-custom-{opened}-dialog/");
    host.runtime()
        .elements()
        .into_iter()
        .find(|element| {
            !element.exiting
                && element.path.contains(&needle)
                && element.key.as_deref() == Some(GLYPH)
        })
        .and_then(|element| element.text_color)
}

fn assert_custom_folder_header_live_recolor(host: &mut Offscreen, target: &Path) {
    open_customize(host, Location::local(target));
    click(host, "customize-icon-2");
    click(host, "customize-color-custom");

    let start = Srgba::rgb(0x34, 0xd3, 0x99).to_color();
    assert_eq!(
        custom::current_header_icon(host.app()),
        Some(EntryIcon::new(EntryKind::Folder, crate::entry_icon::FOLDER).color(start)),
        "Custom Folder Color header uses the folder icon tinted with the initial color"
    );
    assert_eq!(custom_header_glyph_color(host, 1), Some(start));

    drag_in(host, "customize-picker-plane", (0.2, 0.2), (0.8, 0.7));
    let after_plane = custom_header_glyph_color(host, 1).expect("folder header glyph after plane");
    assert_ne!(after_plane, start, "plane drag updates header tint live");
    assert_eq!(
        saved(host, target).0,
        None,
        "plane drag does not save before Apply"
    );

    drag_in(host, "customize-picker-hue", (0.15, 0.5), (0.85, 0.5));
    let after_hue = custom_header_glyph_color(host, 1).expect("folder header glyph after hue");
    assert_ne!(after_hue, after_plane, "hue drag updates header tint live");
    assert_eq!(
        saved(host, target).0,
        None,
        "hue drag does not save before Apply"
    );

    let orange = Srgba::rgb(0xff, 0x88, 0x00).to_color();
    type_hex(host, "#ff8800");
    assert_eq!(
        custom_header_glyph_color(host, 1),
        Some(orange),
        "editing hex updates header tint live before Enter or Apply"
    );
    assert_eq!(
        saved(host, target).0,
        None,
        "hex edit does not save before Apply"
    );

    type_hex(host, "#12");
    assert_eq!(
        custom_header_glyph_color(host, 1),
        Some(after_hue),
        "invalid partial hex keeps the last valid picker tint"
    );

    click(host, "customize-custom-1-secondary");
    assert!(!host.app().customize.custom.is_open());
    assert_eq!(
        saved(host, target).0,
        None,
        "Cancel leaves saved folder color unchanged"
    );

    let cobalt = Srgba::rgb(0x11, 0x22, 0xcc).to_color();
    click(host, "customize-color-custom");
    type_hex(host, "#1122cc");
    assert_eq!(custom_header_glyph_color(host, 2), Some(cobalt));
    tap(host, "customize-custom-2-primary");
    assert_eq!(
        saved(host, target).0,
        Some(FolderColorValue::Custom("#1122cc".to_owned()))
    );
    press(host, Key::Escape, Mods::default());
}

fn assert_custom_file_header_live_recolor(host: &mut Offscreen, root: &Path, shot: &Path) {
    host.app().open(Location::local(root));
    let listed = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, listed), "root listed");
    idle(host);

    let shot_id = shell::id_of(host.app(), &Location::local(shot));
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        assert_eq!(
            commands::run(app, "customize", On::Row((0, shot_id)), tx),
            Outcome::Ran
        );
    });
    idle(host);

    click(host, "customize-color-blue");
    click(host, "customize-icon-2");
    click(host, "customize-color-custom");

    let blue = FolderColorValue::Preset(FolderColor::Blue);
    let blue_color = color_of(&blue).expect("blue preset color");
    assert_eq!(
        custom::current_header_icon(host.app()),
        Some(EntryIcon::new(EntryKind::File, crate::entry_icon::PICTURES).color(blue_color)),
        "Custom File Color header uses the file icon tinted with the item's saved color"
    );
    assert_eq!(custom_header_glyph_color(host, 3), Some(blue_color));

    let coral = Srgba::rgb(0xee, 0x55, 0x22).to_color();
    type_hex(host, "#ee5522");
    assert_eq!(
        custom_header_glyph_color(host, 3),
        Some(coral),
        "editing hex updates the Custom File Color header icon live"
    );
    assert_eq!(saved(host, shot).0, Some(blue.clone()));

    click(host, "customize-custom-3-secondary");
    assert!(!host.app().customize.custom.is_open());
    assert_eq!(
        saved(host, shot).0,
        Some(blue),
        "Cancel keeps the file's previously saved color"
    );
}

#[test]
fn custom_color_dialog_recolors_header_icon_live_for_folders_and_files() {
    hosted(
        MODULE,
        "custom_color_dialog_recolors_header_icon_live_for_folders_and_files",
        |mut host| {
            let folder = fixture();
            let pictures = folder.path().join("pictures");
            let shot = folder.path().join("shot.png");
            std::fs::write(&shot, b"png").expect("image file");

            assert_custom_folder_header_live_recolor(&mut host, &pictures);
            assert_custom_file_header_live_recolor(&mut host, folder.path(), &shot);
        },
    );
}

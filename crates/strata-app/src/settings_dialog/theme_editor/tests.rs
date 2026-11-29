// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::symlink};

use rune::{Key, KeyEvent, Mods};
use rune_kit::syntax::Syntax;
use strata_components::controls::color_picker::Srgba;
use strata_core::storage::writer;
use strata_desktop::settings::{TextSize, settings_path};
use strata_kit::theme::{DEFAULT_ID, Rgba8, Source, parse_custom};

use super::{
    ADD_THEME_KEY, CANCEL_KEY, ColorField, DELETE_CONFIRM_KEY, NAME_KEY, SAVE_KEY, ask_delete,
    confirm_delete, dismiss, on_color_change, open_create, open_edit, save,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    settings_dialog::{PageId, close_settings, open_settings_tx, tests::click},
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process, send_key,
        view::{self, idle},
    },
    theme::{custom, themes_directory},
};

const MODULE: &str = "settings_dialog::theme_editor::tests";

fn open_appearance_settings(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx| {
        app.settings_dialog.set_page(PageId::Appearance);
        open_settings_tx(app, tx);
    });
    idle(host);
}

fn set_picker_color(host: &mut Offscreen, field: ColorField, color: Srgba) {
    host.runtime().update(move |app: &mut App, tx| {
        app.settings_dialog.theme_editor.pickers[field.index()].set_value(color);
        on_color_change(app, tx);
    });
    idle(host);
}

fn set_name(host: &mut Offscreen, text: &str) {
    let text = text.to_owned();
    host.runtime().update(move |app: &mut App, _| {
        app.settings_dialog.theme_editor.name.replace_text(text);
        app.settings_dialog.theme_editor.error = None;
    });
    idle(host);
}

fn write_custom_theme_file(id: &str, name: &str, accent: &str) {
    let dir = themes_directory();
    fs::create_dir_all(&dir).expect("themes directory");
    let contents = format!(
        "name = \"{name}\"\n\
         background = \"#101820\"\n\
         surface = \"#182430\"\n\
         text = \"#e0ebf5\"\n\
         accent = \"{accent}\"\n\
         danger = \"#e5484d\"\n\
         muted = \"#223344\"\n\
         highlight = \"#2a4055\"\n\
         border = \"#354d66\"\n\
         dim_text = \"#8899aa\"\n"
    );
    fs::write(dir.join(format!("{id}.toml")), contents).expect("write custom theme");
}

fn two_window_setup(run: impl FnOnce(Offscreen, Offscreen)) {
    let path = settings_path();
    fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
    fs::write(&path, "mode = \"theme\"\ntheme = \"azure-glow\"\n").expect("write settings");
    let settings = startup::load_settings();
    let ui = UiThread::claim().expect("the UI thread");
    let first = Offscreen::new(ui, settings);
    let second = Offscreen::new(ui, shell::share_settings(first.app()));
    run(first, second);
}

#[test]
fn slugify_unique_id_and_toml_round_trip_follow_rules() {
    assert_eq!(custom::slugify("Ocean Blue"), "ocean-blue");
    assert_eq!(custom::slugify("  Tokyo -- Night!  "), "tokyo-night");
    assert_eq!(custom::slugify("日本語"), "");

    assert_eq!(
        custom::custom_theme_id("Ocean Blue", |_| false),
        "ocean-blue"
    );
    assert_eq!(custom::custom_theme_id("日本語", |_| false), "custom-theme");
    assert_eq!(
        custom::custom_theme_id("Dracula", |id| id == "dracula" || id == "dracula-2"),
        "dracula-3"
    );

    let mut colors = strata_kit::theme::Library::default()
        .resolve(Some("azure-glow"))
        .colors;
    colors.background = Rgba8 {
        r: 0x0c,
        g: 0x1a,
        b: 0x2b,
        a: 0xcc,
    };
    let tricky_name = "Midnight \"Pro\" \\ 日本語";
    let toml = custom::format_custom_theme_toml(tricky_name, &colors);
    let parsed = parse_custom("midnight-pro", &toml).expect("round-trip custom TOML");
    assert_eq!(parsed.name, tricky_name);
    assert_eq!(parsed.colors.background, colors.background);
    assert!(parsed.colors.syntax.keyword.is_some());
}

#[test]
fn add_theme_previews_live_across_windows_cancels_cleanly_and_saves_all_tokens() {
    in_own_process(
        &format!(
            "{MODULE}::add_theme_previews_live_across_windows_cancels_cleanly_and_saves_all_tokens"
        ),
        &[],
        || {
            two_window_setup(|mut first, mut second| {
                let original_accent = first.app().look.kit.c.bg_accent;
                let original_string = first.app().look.syntax.color(Syntax::String);
                let original_preproc = first.app().look.syntax_extra.preprocessor;

                open_appearance_settings(&mut first);
                click(&mut first, ADD_THEME_KEY);
                assert!(first.app().settings_dialog.theme_editor.is_open());

                // Every color field button is mounted and named after its field.
                let tree = first.tree();
                for field in ColorField::ALL {
                    let key = format!("{}-button", field.element_key());
                    let nodes = view::all(&tree, &|node| node["key"] == key);
                    assert_eq!(nodes.len(), 1, "missing color picker button {key}");
                    assert_eq!(view::text(nodes[0], "name"), field.label_key());
                }

                // Live preview updates UI and syntax colors across all open windows.
                let preview_accent = Srgba::rgb(0x13, 0x57, 0x9b);
                let preview_syntax = Srgba::rgb(0x12, 0x3a, 0xbc);
                set_picker_color(&mut first, ColorField::Accent, preview_accent);
                for field in [
                    ColorField::SyntaxKeyword,
                    ColorField::SyntaxString,
                    ColorField::SyntaxConstant,
                    ColorField::SyntaxType,
                    ColorField::SyntaxPreprocessor,
                ] {
                    set_picker_color(&mut first, field, preview_syntax);
                }

                let expected_accent = Rgba8::rgb(0x13, 0x57, 0x9b).color();
                let expected_syntax = Rgba8::rgb(0x12, 0x3a, 0xbc).color();
                assert_eq!(first.app().look.kit.c.bg_accent, expected_accent);
                assert_eq!(
                    first.app().look.syntax.color(Syntax::String),
                    expected_syntax
                );
                assert_eq!(first.app().look.syntax_extra.preprocessor, expected_syntax);
                assert!(
                    second.run_until(PATIENCE, |h| {
                        h.app().look.kit.c.bg_accent == expected_accent
                            && h.app().look.syntax.color(Syntax::String) == expected_syntax
                    }),
                    "second window receives live preview"
                );

                // Changing text size while previewing keeps the preview active.
                first.runtime().update(|app: &mut App, tx| {
                    shell::saved(app).change(|s| s.text_size = TextSize::new(16));
                    shell::follow_look_tx(app, tx);
                });
                assert_eq!(first.app().look.kit.c.bg_accent, expected_accent);

                // Second Add theme click keeps the open create draft.
                set_name(&mut first, "Draft Name");
                first.runtime().update(open_create);
                assert_eq!(
                    first.app().settings_dialog.theme_editor.name.text,
                    "Draft Name"
                );

                // Cancel discards the preview in all open windows and resets the form.
                click(&mut first, CANCEL_KEY);
                assert!(!first.app().settings_dialog.theme_editor.is_open());
                assert!(
                    first
                        .app()
                        .settings_dialog
                        .theme_editor
                        .name
                        .text
                        .is_empty()
                );
                assert_eq!(first.app().look.kit.c.bg_accent, original_accent);
                assert_eq!(
                    first.app().look.syntax.color(Syntax::String),
                    original_string
                );
                assert_eq!(first.app().look.syntax_extra.preprocessor, original_preproc);
                assert!(
                    second.run_until(PATIENCE, |h| {
                        h.app().look.kit.c.bg_accent == original_accent
                    }),
                    "second window restores saved theme after Cancel"
                );

                // Reopen, edit colors, and save a new custom theme.
                click(&mut first, ADD_THEME_KEY);
                set_picker_color(&mut first, ColorField::Accent, preview_accent);
                for field in [
                    ColorField::SyntaxKeyword,
                    ColorField::SyntaxString,
                    ColorField::SyntaxConstant,
                    ColorField::SyntaxType,
                    ColorField::SyntaxPreprocessor,
                ] {
                    set_picker_color(&mut first, field, preview_syntax);
                }
                set_name(&mut first, "Ocean Blue");
                click(&mut first, SAVE_KEY);

                assert!(
                    first.run_until(PATIENCE, |h| {
                        !h.app().settings_dialog.theme_editor.is_open()
                            && shell::preferences(h.app()).theme == "ocean-blue"
                    }),
                    "new custom theme saves and becomes selected"
                );
                assert!(!shell::saved_previewing(first.app()));
                assert_eq!(first.app().look.kit.c.bg_accent, expected_accent);
                assert_eq!(
                    first.app().look.syntax.color(Syntax::String),
                    expected_syntax
                );
                assert!(
                    second.run_until(PATIENCE, |h| {
                        shell::preferences(h.app()).theme == "ocean-blue"
                            && h.app().look.kit.c.bg_accent == expected_accent
                            && shell::themes(h.app()).custom_theme("ocean-blue").is_some()
                    }),
                    "second window reloads and applies newly saved custom theme"
                );

                let source = fs::read_to_string(themes_directory().join("ocean-blue.toml"))
                    .expect("saved theme file");
                let parsed = parse_custom("ocean-blue", &source).expect("valid saved TOML");
                assert_eq!(parsed.name, "Ocean Blue");
                assert_eq!(parsed.colors.accent, Rgba8::rgb(0x13, 0x57, 0x9b));
                assert_eq!(
                    parsed.colors.syntax.keyword,
                    Some(Rgba8::rgb(0x12, 0x3a, 0xbc))
                );
                assert_eq!(
                    parsed.colors.syntax.string,
                    Some(Rgba8::rgb(0x12, 0x3a, 0xbc))
                );
                assert_eq!(
                    parsed.colors.syntax.constant,
                    Some(Rgba8::rgb(0x12, 0x3a, 0xbc))
                );
                assert_eq!(
                    parsed.colors.syntax.type_,
                    Some(Rgba8::rgb(0x12, 0x3a, 0xbc))
                );
                assert_eq!(
                    parsed.colors.syntax.preprocessor,
                    Some(Rgba8::rgb(0x12, 0x3a, 0xbc))
                );
            });
        },
    );
}

#[test]
fn validation_rejects_blank_name_and_invalid_hex_without_writing_files() {
    hosted(
        MODULE,
        "validation_rejects_blank_name_and_invalid_hex_without_writing_files",
        |mut host| {
            open_appearance_settings(&mut host);
            click(&mut host, ADD_THEME_KEY);

            // Blank name rejected.
            set_name(&mut host, "   ");
            click(&mut host, SAVE_KEY);
            assert!(host.app().settings_dialog.theme_editor.is_open());
            assert_eq!(
                host.app().settings_dialog.theme_editor.error.as_deref(),
                Some("Enter a theme name")
            );
            assert!(!themes_directory().exists());

            // Invalid hex in a color picker rejected.
            set_name(&mut host, "Valid Name");
            host.runtime().update(|app: &mut App, _| {
                let picker =
                    &mut app.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
                picker.edit_mut().replace_text("#not-a-color");
                picker.edited();
            });
            idle(&mut host);
            click(&mut host, SAVE_KEY);
            assert!(host.app().settings_dialog.theme_editor.is_open());
            assert_eq!(
                host.app().settings_dialog.theme_editor.error.as_deref(),
                Some("Every color must be a valid CSS color")
            );
            assert!(!themes_directory().exists());
        },
    );
}

#[test]
fn saving_new_theme_never_overwrites_existing_files_or_symlinks_and_supports_non_ascii() {
    in_own_process(
        &format!(
            "{MODULE}::saving_new_theme_never_overwrites_existing_files_or_symlinks_and_supports_non_ascii"
        ),
        &[],
        || {
            let dir = themes_directory();
            let dotfiles = dir.parent().expect("config dir").join("dotfiles");
            fs::create_dir_all(&dir).expect("themes dir");
            fs::create_dir_all(&dotfiles).expect("dotfiles dir");
            fs::write(dir.join("ocean-blue.toml"), "not valid toml").expect("broken file");
            fs::write(dotfiles.join("broken.toml"), "name = [").expect("broken dotfile");
            symlink(dotfiles.join("broken.toml"), dir.join("ocean-blue-2.toml"))
                .expect("link to broken dotfile");
            symlink(dotfiles.join("missing.toml"), dir.join("ocean-blue-3.toml"))
                .expect("dangling link");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, settings);
            open_appearance_settings(&mut host);
            host.runtime().update(open_create);
            set_name(&mut host, "Ocean Blue");
            host.runtime().update(save);

            assert!(
                host.run_until(PATIENCE, |h| shell::preferences(h.app()).theme
                    == "ocean-blue-4"),
                "skips invalid file, broken symlink, and dangling symlink"
            );
            assert_eq!(
                fs::read_to_string(dir.join("ocean-blue.toml")).expect("broken file preserved"),
                "not valid toml"
            );
            assert_eq!(
                fs::read_link(dir.join("ocean-blue-3.toml")).expect("dangling link preserved"),
                dotfiles.join("missing.toml")
            );

            // Non-ASCII name saves under fallback custom-theme.toml keeping exact display name.
            host.runtime().update(open_create);
            set_name(&mut host, "日本語");
            host.runtime().update(save);
            assert!(
                host.run_until(PATIENCE, |h| shell::preferences(h.app()).theme
                    == "custom-theme"),
                "non-ASCII name uses fallback id"
            );
            let saved = parse_custom(
                "custom-theme",
                &fs::read_to_string(dir.join("custom-theme.toml")).expect("saved file"),
            )
            .expect("valid TOML");
            assert_eq!(saved.name, "日本語");
        },
    );
}

#[test]
fn editing_and_deleting_custom_theme_updates_disk_and_all_windows_with_clean_fallback() {
    in_own_process(
        &format!(
            "{MODULE}::editing_and_deleting_custom_theme_updates_disk_and_all_windows_with_clean_fallback"
        ),
        &[],
        || {
            write_custom_theme_file("my-theme", "My Theme", "#22aa44");
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("config dir");
            fs::write(&path, "mode = \"theme\"\ntheme = \"my-theme\"\n").expect("settings");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("ui thread");
            let mut first = Offscreen::new(ui, settings);
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            assert_eq!(shell::preferences(first.app()).theme, "my-theme");

            open_appearance_settings(&mut first);
            first
                .runtime()
                .update(|app, tx| open_edit(app, "my-theme", tx));
            idle(&mut first);
            assert!(first.app().settings_dialog.theme_editor.is_open());
            assert_eq!(
                first.app().settings_dialog.theme_editor.name.text,
                "My Theme"
            );

            // Edit name & accent color, save in place.
            let updated_accent = Srgba::rgb(0xaa, 0x33, 0xcc);
            set_name(&mut first, "My Edited Theme");
            set_picker_color(&mut first, ColorField::Accent, updated_accent);
            first.runtime().update(save);

            let expected = Rgba8::rgb(0xaa, 0x33, 0xcc).color();
            assert!(
                first.run_until(PATIENCE, |h| {
                    !h.app().settings_dialog.theme_editor.is_open()
                        && shell::themes(h.app())
                            .custom_theme("my-theme")
                            .is_some_and(|t| t.name == "My Edited Theme")
                }),
                "edited custom theme reloads in place"
            );
            assert_eq!(first.app().look.kit.c.bg_accent, expected);
            assert!(
                second.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == expected
                        && shell::themes(h.app())
                            .custom_theme("my-theme")
                            .is_some_and(|t| t.name == "My Edited Theme")
                }),
                "second window applies edited custom theme live"
            );

            // Delete the active custom theme; both windows fall back cleanly to DEFAULT_ID.
            first.runtime().update(|app, tx| {
                ask_delete(app, "my-theme".to_owned(), "My Edited Theme".to_owned(), tx);
            });
            idle(&mut first);
            assert!(first.app().settings_dialog.theme_editor.confirm_open());
            click(&mut first, DELETE_CONFIRM_KEY);

            let default_accent = shell::themes(first.app())
                .library()
                .resolve(Some(DEFAULT_ID))
                .look()
                .kit
                .c
                .bg_accent;
            assert!(
                first.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).theme == DEFAULT_ID
                        && shell::themes(h.app()).custom_theme("my-theme").is_none()
                        && h.app().look.kit.c.bg_accent == default_accent
                }),
                "deleting active custom theme falls back to default theme"
            );
            assert!(!themes_directory().join("my-theme.toml").exists());
            assert!(
                second.run_until(PATIENCE, |h| {
                    shell::preferences(h.app()).theme == DEFAULT_ID
                        && shell::themes(h.app()).custom_theme("my-theme").is_none()
                        && h.app().look.kit.c.bg_accent == default_accent
                }),
                "second window adopts default theme after active custom theme is deleted"
            );
        },
    );
}

#[test]
fn deleting_bundled_override_restores_bundled_theme_and_closes_active_editor() {
    in_own_process(
        &format!(
            "{MODULE}::deleting_bundled_override_restores_bundled_theme_and_closes_active_editor"
        ),
        &[],
        || {
            write_custom_theme_file("dracula", "Custom Dracula", "#010203");
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("config dir");
            fs::write(&path, "mode = \"theme\"\ntheme = \"dracula\"\n").expect("settings");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, settings);
            assert_eq!(
                shell::themes(host.app())
                    .resolved_theme(shell::preferences(host.app()))
                    .source,
                Source::Custom
            );

            open_appearance_settings(&mut host);
            host.runtime()
                .update(|app, tx| open_edit(app, "dracula", tx));
            set_picker_color(&mut host, ColorField::Accent, Srgba::rgb(0x99, 0x88, 0x77));
            host.runtime().update(|app, tx| {
                ask_delete(app, "dracula".to_owned(), "Custom Dracula".to_owned(), tx);
                confirm_delete(app, tx);
            });

            assert!(
                host.run_until(PATIENCE, |h| {
                    !h.app().settings_dialog.theme_editor.is_open()
                        && shell::themes(h.app())
                            .resolved_theme(shell::preferences(h.app()))
                            .source
                            == Source::Bundled
                }),
                "deleting a bundled override restores bundled dracula and closes editor"
            );
            assert_eq!(shell::preferences(host.app()).theme, "dracula");
        },
    );
}

#[test]
fn closing_settings_or_window_discards_preview_without_cancelling_another_windows_preview() {
    in_own_process(
        &format!(
            "{MODULE}::closing_settings_or_window_discards_preview_without_cancelling_another_windows_preview"
        ),
        &[],
        || {
            two_window_setup(|mut first, mut second| {
                let original_accent = first.app().look.kit.c.bg_accent;
                let first_accent = Srgba::rgb(0x11, 0x66, 0xaa);
                let second_accent = Srgba::rgb(0xcc, 0x44, 0x22);

                open_appearance_settings(&mut first);
                open_appearance_settings(&mut second);
                first.runtime().update(open_create);
                second.runtime().update(open_create);

                // First window previews, then second window supersedes it.
                set_picker_color(&mut first, ColorField::Accent, first_accent);
                set_picker_color(&mut second, ColorField::Accent, second_accent);
                assert!(first.run_until(PATIENCE, |h| {
                    h.app().look.kit.c.bg_accent == Rgba8::rgb(0xcc, 0x44, 0x22).color()
                }));

                // Closing first window's Settings must keep second window's newer preview!
                first.runtime().update(|app, _| close_settings(app));
                idle(&mut first);
                assert!(shell::saved_previewing(second.app()));
                assert_eq!(
                    second.app().look.kit.c.bg_accent,
                    Rgba8::rgb(0xcc, 0x44, 0x22).color()
                );

                // Dropping the second window discards its preview and restores first window's look.
                drop(second);
                assert!(
                    first.run_until(PATIENCE, |h| {
                        !shell::saved_previewing(h.app())
                            && h.app().look.kit.c.bg_accent == original_accent
                    }),
                    "dropping window with active preview restores remaining windows"
                );

                // Pressing Escape in the theme name field dismisses the editor cleanly.
                open_appearance_settings(&mut first);
                first.runtime().update(open_create);
                idle(&mut first);
                assert!(first.app().settings_dialog.theme_editor.is_open());

                // Opening a color picker popover claims Popover focus; Escape closes only the popover.
                click(&mut first, "settings-theme-color-accent-button");
                assert!(first.app().settings_dialog.theme_editor.popover_open());
                send_key(
                    &mut first,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
                idle(&mut first);
                assert!(!first.app().settings_dialog.theme_editor.popover_open());
                assert!(first.app().settings_dialog.is_open());
                assert!(first.app().settings_dialog.theme_editor.is_open());

                first
                    .runtime()
                    .update(|_: &mut App, tx| tx.focus(NAME_KEY, true));
                idle(&mut first);
                send_key(
                    &mut first,
                    KeyEvent {
                        key: Key::Escape,
                        mods: Mods::default(),
                    },
                );
                idle(&mut first);
                assert!(!first.app().settings_dialog.theme_editor.is_open());
                writer::settle();
                let _ = dismiss;
            });
        },
    );
}

#[test]
fn editing_and_deleting_symlinked_custom_theme_preserves_link_on_edit_and_target_on_delete() {
    in_own_process(
        &format!(
            "{MODULE}::editing_and_deleting_symlinked_custom_theme_preserves_link_on_edit_and_target_on_delete"
        ),
        &[],
        || {
            let dir = themes_directory();
            let dotfiles = dir.parent().expect("config dir").join("dotfiles");
            fs::create_dir_all(&dir).expect("themes dir");
            fs::create_dir_all(&dotfiles).expect("dotfiles dir");
            let target = dotfiles.join("linked-theme.toml");
            let link = dir.join("linked-theme.toml");
            fs::write(
                &target,
                "name = \"Linked\"\nbackground = \"#101820\"\nsurface = \"#182430\"\n\
                 text = \"#e0ebf5\"\naccent = \"#22aa44\"\ndanger = \"#e5484d\"\n\
                 muted = \"#223344\"\nhighlight = \"#2a4055\"\nborder = \"#354d66\"\n\
                 dim_text = \"#8899aa\"\n",
            )
            .expect("write dotfile");
            symlink(&target, &link).expect("create symlink");

            let settings = startup::load_settings();
            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, settings);
            open_appearance_settings(&mut host);

            // "Your themes" heading and Edit/Delete controls are mounted for custom themes.
            let tree = host.tree();
            assert!(!view::all(&tree, &|n| n["key"] == "settings-your-themes-heading").is_empty());
            assert!(
                !view::all(&tree, &|n| n["key"] == "settings-theme-edit-linked-theme").is_empty()
            );
            assert!(
                !view::all(&tree, &|n| n["key"] == "settings-theme-delete-linked-theme").is_empty()
            );

            host.runtime()
                .update(|app, tx| open_edit(app, "linked-theme", tx));
            set_name(&mut host, "Linked Updated");
            host.runtime().update(save);
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app())
                        .custom_theme("linked-theme")
                        .is_some_and(|t| t.name == "Linked Updated")
                }),
                "edited symlinked theme reloads"
            );
            assert_eq!(fs::read_link(&link).expect("symlink preserved"), target);
            assert!(
                fs::read_to_string(&target)
                    .expect("dotfile updated")
                    .contains("Linked Updated")
            );

            // Deleting removes the symlink in themes_directory() while keeping the dotfile target.
            host.runtime().update(|app, tx| {
                ask_delete(
                    app,
                    "linked-theme".to_owned(),
                    "Linked Updated".to_owned(),
                    tx,
                );
                confirm_delete(app, tx);
            });
            assert!(
                host.run_until(PATIENCE, |h| {
                    shell::themes(h.app())
                        .custom_theme("linked-theme")
                        .is_none()
                }),
                "deleted symlinked theme disappears from catalog"
            );
            assert!(fs::symlink_metadata(&link).is_err());
            assert!(target.is_file(), "dotfile target stays intact");
        },
    );
}

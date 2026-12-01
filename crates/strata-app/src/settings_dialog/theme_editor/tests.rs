// SPDX-License-Identifier: MIT

use std::{collections::HashSet, fs, os::unix::fs::symlink};

use rune::{Key, KeyEvent, Mods};
use rune_kit::syntax::Syntax;
use strata_components::controls::color_picker::Srgba;
use strata_core::{i18n::tr, storage::writer};
use strata_desktop::settings::{TextSize, settings_path};
use strata_kit::theme::{DEFAULT_ID, Rgba8, Source, parse_custom};

use super::{
    ADD_THEME_KEY, CANCEL_KEY, ColorField, DELETE_CONFIRM_KEY, EDITOR_HEADING_KEY,
    EDITOR_PANEL_KEY, EditorError, NAME_KEY, SAVE_KEY, ask_delete, confirm_delete, dismiss,
    finish_save, on_color_change, open_create, open_edit, save,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        appearance_page::{
            BUILTIN_THEMES_HEADING_KEY, THEME_CATALOG_SCROLL_KEY, YOUR_THEMES_HEADING_KEY,
        },
        close_settings,
        controls::PAGE_SCROLL,
        dismiss_settings_or_notice, open_settings_tx,
        tests::{click, click_at, element_help, has_state, node_bounds, press, resize_window},
    },
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process, send_key,
        view::{self, idle},
    },
    theme::{
        ColorScheme, LookContext,
        custom::{self, CustomThemeId, ThemeDraft, ThemeName},
        themes_directory,
    },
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
    let name = |raw: &str| ThemeName::parse(raw).expect("valid theme name");
    assert_eq!(custom::slugify(&name("Ocean Blue")), "ocean-blue");
    assert_eq!(custom::slugify(&name("  Tokyo -- Night!  ")), "tokyo-night");
    assert_eq!(custom::slugify(&name("日本語")), "");

    assert_eq!(
        custom::custom_theme_id(&name("Ocean Blue"), |_| false),
        "ocean-blue"
    );
    assert_eq!(
        custom::custom_theme_id(&name("日本語"), |_| false),
        "custom-theme"
    );
    assert_eq!(
        custom::custom_theme_id(&name("Dracula"), |id| id == "dracula" || id == "dracula-2"),
        "dracula-3"
    );

    for bad_id in ["", ".", "..", "a/b", "a\\b", "bad\0id"] {
        let err = CustomThemeId::parse(bad_id).expect_err("reject unsafe theme id");
        assert!(
            custom::save_error_text(&err).starts_with("Could not save the theme:"),
            "invalid theme id uses localized save error template for {bad_id:?}"
        );
    }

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
    let draft = ThemeDraft {
        name: name(tricky_name),
        colors,
    };
    let toml = custom::format_custom_theme_toml(&draft);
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
                let preview_syntax = Srgba::rgb(0x4a, 0x9e, 0xff);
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
                let expected_syntax = Rgba8::rgb(0x4a, 0x9e, 0xff).color();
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
                    Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                );
                assert_eq!(
                    parsed.colors.syntax.string,
                    Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                );
                assert_eq!(
                    parsed.colors.syntax.constant,
                    Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                );
                assert_eq!(
                    parsed.colors.syntax.type_,
                    Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                );
                assert_eq!(
                    parsed.colors.syntax.preprocessor,
                    Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                );
            });
        },
    );
}

fn name_input_invalid(host: &mut Offscreen) -> bool {
    let tree = host.tree();
    let inputs = view::all(&tree, &|node| {
        node["role"] == "text-input" && view::text(node, "name") == "Theme name"
    });
    assert_eq!(inputs.len(), 1, "expected one Theme name text-input");
    inputs[0]["states"]
        .as_array()
        .is_some_and(|states| states.iter().any(|state| state == "invalid"))
}

fn assert_validation_rejected(host: &mut Offscreen, expected: EditorError, invalid_name: bool) {
    let actual = (
        host.app().settings_dialog.theme_editor.is_open(),
        host.app().settings_dialog.theme_editor.error.clone(),
        name_input_invalid(host),
        themes_directory().exists(),
    );
    assert_eq!(actual, (true, Some(expected), invalid_name, false));
}

#[test]
fn validation_rejects_blank_name_and_invalid_hex_without_writing_files() {
    hosted(
        MODULE,
        "validation_rejects_blank_name_and_invalid_hex_without_writing_files",
        |mut host| {
            open_appearance_settings(&mut host);
            click(&mut host, ADD_THEME_KEY);

            // Blank name rejected and marks name input invalid.
            set_name(&mut host, "   ");
            click(&mut host, SAVE_KEY);
            assert_validation_rejected(
                &mut host,
                EditorError::Name("Enter a theme name".to_owned()),
                true,
            );

            // Invalid hex in a color picker rejected without marking name input invalid.
            set_name(&mut host, "Valid Name");
            host.runtime().update(|app: &mut App, _| {
                let picker =
                    &mut app.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
                picker.edit_mut().replace_text("#not-a-color");
                picker.edited();
            });
            idle(&mut host);
            click(&mut host, SAVE_KEY);
            assert_validation_rejected(
                &mut host,
                EditorError::Other("Every color must be a valid CSS color".to_owned()),
                false,
            );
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

#[test]
fn saving_hashless_hex_commits_and_clamps_syntax_alpha() {
    hosted(
        MODULE,
        "saving_hashless_hex_commits_and_clamps_syntax_alpha",
        |mut host| {
            open_appearance_settings(&mut host);
            click(&mut host, ADD_THEME_KEY);
            set_name(&mut host, "Hashless Theme");

            host.runtime().update(|app: &mut App, _| {
                let accent =
                    &mut app.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
                accent.edit_mut().replace_text("ff00aa");
                accent.edited();
                assert!(!accent.invalid());

                let keyword = &mut app.settings_dialog.theme_editor.pickers
                    [ColorField::SyntaxKeyword.index()];
                keyword.edit_mut().replace_text("11223380");
                keyword.edited();
                assert!(!keyword.invalid());
            });
            idle(&mut host);
            click(&mut host, SAVE_KEY);

            assert!(
                host.run_until(PATIENCE, |h| {
                    !h.app().settings_dialog.theme_editor.is_open()
                        && shell::preferences(h.app()).theme == "hashless-theme"
                }),
                "hashless hex saves without error"
            );
            let source = fs::read_to_string(themes_directory().join("hashless-theme.toml"))
                .expect("saved theme file");
            let parsed = parse_custom("hashless-theme", &source).expect("valid TOML");
            assert_eq!(parsed.colors.accent, Rgba8::rgb(0xff, 0x00, 0xaa));
            assert_eq!(
                parsed.colors.syntax.keyword,
                Some(Rgba8::rgb(0x11, 0x22, 0x33))
            );
        },
    );
}

fn write_fake_omarchy_state() {
    let dir = crate::launch::home_directory().join(".local/state/omarchy/current");
    fs::create_dir_all(dir.join("theme")).expect("omarchy theme dir");
    fs::write(dir.join("theme.name"), "test-omarchy\n").expect("omarchy theme name");
    fs::write(
        dir.join("theme/colors.toml"),
        "background = \"#0b1020\"\nforeground = \"#eef4ff\"\naccent = \"#44dd88\"\n",
    )
    .expect("omarchy colors");
}

fn preview_accent_for(host: &Offscreen, preview: &strata_kit::theme::Theme) -> rune::Color {
    shell::themes(host.app())
        .build_look(
            shell::preferences(host.app()),
            LookContext {
                transparency: shell::transparency(host.app()),
                animations_allowed: false,
                system_reduced_motion: false,
                window_active: true,
                text_scale: shell::text_scale(host.app()),
                preview: Some(preview),
            },
        )
        .kit
        .c
        .bg_accent
}

fn assert_omarchy_preview_precedence(host: &mut Offscreen, omarchy_accent: rune::Color) {
    let mut preview_theme = shell::themes(host.app())
        .library()
        .resolve(Some("azure-glow"))
        .clone();
    preview_theme.colors.accent = Rgba8::rgb(0xde, 0x11, 0x99);
    assert_eq!(preview_accent_for(host, &preview_theme), omarchy_accent);

    // If Omarchy disappears at runtime while mode stays "omarchy", preview works again.
    fs::remove_dir_all(crate::launch::home_directory().join(".local/state/omarchy"))
        .expect("remove fake omarchy");
    host.runtime().update(|app: &mut App, _| {
        assert!(shell::reload_omarchy(app));
    });
    idle(host);
    assert_eq!(
        preview_accent_for(host, &preview_theme),
        Rgba8::rgb(0xde, 0x11, 0x99).color()
    );
}

#[test]
fn mode_switches_clear_and_override_live_theme_preview_across_windows() {
    in_own_process(
        &format!("{MODULE}::mode_switches_clear_and_override_live_theme_preview_across_windows"),
        &[],
        || {
            write_fake_omarchy_state();
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(&path, "mode = \"theme\"\ntheme = \"catppuccin-mocha\"\n")
                .expect("write settings");

            let ui = UiThread::claim().expect("ui thread");
            let mut first = Offscreen::new(ui, startup::load_settings());
            let mut second = Offscreen::new(ui, shell::share_settings(first.app()));
            shell::themes(first.app())
                .system_appearance()
                .set_portal_scheme(ColorScheme::PreferLight);
            assert!(first.run_until(PATIENCE, |h| shell::themes(h.app()).system_available()));

            open_appearance_settings(&mut first);
            open_appearance_settings(&mut second);
            first.runtime().update(open_create);
            idle(&mut first);

            let preview_accent = Srgba::rgb(0xde, 0x11, 0x99);
            set_picker_color(&mut first, ColorField::Accent, preview_accent);
            assert!(shell::saved_previewing(first.app()));

            // Toggling Follow system light/dark mode closes the editor and clears preview across windows.
            click(&mut first, "settings-switch-system-light-dark-mode");
            let latte_accent = shell::themes(first.app())
                .library()
                .resolve(Some("catppuccin-latte"))
                .look()
                .kit
                .c
                .bg_accent;
            assert!(!first.app().settings_dialog.theme_editor.is_open());
            assert!(!shell::saved_previewing(first.app()));
            assert_eq!(first.app().look.kit.c.bg_accent, latte_accent);
            assert!(second.run_until(PATIENCE, |h| {
                !shell::saved_previewing(h.app()) && h.app().look.kit.c.bg_accent == latte_accent
            }));

            // Starting a preview in Window 1 and toggling Follow Omarchy in Window 2 clears preview.
            first.runtime().update(open_create);
            idle(&mut first);
            set_picker_color(&mut first, ColorField::Accent, preview_accent);
            assert!(second.run_until(PATIENCE, |h| shell::saved_previewing(h.app())));
            click(&mut second, "settings-switch-omarchy");
            let omarchy_accent = Rgba8::rgb(0x44, 0xdd, 0x88).color();
            assert!(!shell::saved_previewing(second.app()));
            assert_eq!(second.app().look.kit.c.bg_accent, omarchy_accent);
            assert!(first.run_until(PATIENCE, |h| {
                !shell::saved_previewing(h.app()) && h.app().look.kit.c.bg_accent == omarchy_accent
            }));

            assert_omarchy_preview_precedence(&mut first, omarchy_accent);
        },
    );
}

#[test]
fn name_key_ignores_ime_composition_and_accepts_ctrl_bracket_escape() {
    in_own_process(
        &format!("{MODULE}::name_key_ignores_ime_composition_and_accepts_ctrl_bracket_escape"),
        &[],
        || {
            let path = settings_path();
            fs::create_dir_all(path.parent().expect("config dir")).expect("create config dir");
            fs::write(
                &path,
                "mode = \"theme\"\ntheme = \"azure-glow\"\n\
                 [keymap.default]\nescape = [\"Escape\", \"<Control>bracketleft\"]\n",
            )
            .expect("write settings");
            let ui = UiThread::claim().expect("ui thread");
            let mut host = Offscreen::new(ui, startup::load_settings());

            open_appearance_settings(&mut host);
            host.runtime().update(open_create);
            idle(&mut host);
            host.runtime()
                .update(|_: &mut App, tx| tx.focus(NAME_KEY, true));
            idle(&mut host);

            // While IME preedit is active, Enter and Escape do not save or dismiss the editor.
            host.runtime()
                .ime(rune::Ime::Preedit("あ".into(), Some((0, 3)), Vec::new()));
            idle(&mut host);
            assert!(host.app().settings_dialog.theme_editor.name.is_composing());

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            idle(&mut host);
            assert!(host.app().settings_dialog.theme_editor.is_open());
            assert!(host.app().settings_dialog.theme_editor.error.is_none());

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Escape,
                    mods: Mods::default(),
                },
            );
            idle(&mut host);
            assert!(host.app().settings_dialog.theme_editor.is_open());

            // Clearing preedit lets structural Escape alias Ctrl+[ dismiss the editor.
            host.runtime()
                .ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
            idle(&mut host);
            assert!(!host.app().settings_dialog.theme_editor.name.is_composing());

            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('['),
                    mods: Mods {
                        ctrl: true,
                        cmd: true,
                        ..Mods::default()
                    },
                },
            );
            idle(&mut host);
            assert!(!host.app().settings_dialog.theme_editor.is_open());
        },
    );
}

#[test]
fn stale_async_save_completion_after_dismiss_or_reopen_does_not_clobber_editor() {
    hosted(
        MODULE,
        "stale_async_save_completion_after_dismiss_or_reopen_does_not_clobber_editor",
        |mut host| {
            open_appearance_settings(&mut host);
            host.runtime().update(open_create);
            idle(&mut host);
            let stale_generation = host.app().settings_dialog.theme_editor.save_generation;
            let initial_theme = shell::preferences(host.app()).theme.clone();

            // Dismissing and reopening creates a new generation with a fresh draft.
            host.runtime().update(dismiss);
            host.runtime().update(open_create);
            set_name(&mut host, "Fresh Draft");

            write_custom_theme_file("stale-theme", "Stale Theme", "#12aa88");
            host.runtime().update(move |app, tx| {
                finish_save(app, stale_generation, Ok("stale-theme".to_owned()), tx);
            });
            idle(&mut host);
            assert_eq!(
                (
                    shell::themes(host.app())
                        .custom_theme("stale-theme")
                        .is_some(),
                    host.app().settings_dialog.theme_editor.is_open(),
                    host.app().settings_dialog.theme_editor.name.text.as_str(),
                    shell::preferences(host.app()).theme.as_str(),
                ),
                (true, true, "Fresh Draft", initial_theme.as_str())
            );

            // A stale save error also leaves the active form error untouched.
            host.runtime().update(move |app, tx| {
                finish_save(
                    app,
                    stale_generation,
                    Err(std::io::Error::other("stale failure")),
                    tx,
                );
            });
            idle(&mut host);
            assert_eq!(
                (
                    host.app().settings_dialog.theme_editor.error.is_none(),
                    host.app().settings_dialog.theme_editor.is_open(),
                ),
                (true, true)
            );
        },
    );
}

#[test]
fn escape_via_dialog_dismiss_cancels_open_color_picker_instead_of_committing() {
    hosted(
        MODULE,
        "escape_via_dialog_dismiss_cancels_open_color_picker_instead_of_committing",
        |mut host| {
            open_appearance_settings(&mut host);
            click(&mut host, ADD_THEME_KEY);
            let opening_color = host
                .app()
                .settings_dialog
                .theme_editor
                .picker(ColorField::Accent)
                .value();

            click(&mut host, "settings-theme-color-accent-button");
            assert!(host.app().settings_dialog.theme_editor.popover_open());

            let edited = Srgba::rgb(0xee, 0x22, 0x77);
            set_picker_color(&mut host, ColorField::Accent, edited);
            assert_eq!(
                host.app()
                    .settings_dialog
                    .theme_editor
                    .picker(ColorField::Accent)
                    .value(),
                edited
            );

            host.runtime().update(dismiss_settings_or_notice);
            idle(&mut host);

            let state = &host.app().settings_dialog.theme_editor;
            assert!(!state.popover_open() && state.is_open());
            assert!(host.app().settings_dialog.is_open());
            assert_eq!(state.picker(ColorField::Accent).value(), opening_color);
            let expected_look = Rgba8 {
                r: opening_color.r,
                g: opening_color.g,
                b: opening_color.b,
                a: opening_color.a,
            }
            .color();
            assert_eq!(host.app().look.kit.c.bg_accent, expected_look);
            assert!(!state.recent.contains(&edited));
        },
    );
}

#[test]
fn theme_editor_color_picker_confirms_via_hex_return_and_done_button() {
    hosted(
        MODULE,
        "theme_editor_color_picker_confirms_via_hex_return_and_done_button",
        |mut host| {
            open_appearance_settings(&mut host);
            click(&mut host, ADD_THEME_KEY);

            // Open Background popover, enter a valid hex color, and confirm with Return.
            click(&mut host, "settings-theme-color-background-button");
            assert!(host.app().settings_dialog.theme_editor.popover_open());
            host.runtime().update(|_: &mut App, tx| {
                tx.focus("settings-theme-color-background-hex", true);
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Command('a'),
                    mods: Mods {
                        ctrl: true,
                        ..Mods::default()
                    },
                },
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Text("#ff0000".into()),
                    mods: Mods::default(),
                },
            );
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            idle(&mut host);

            let red = Srgba::rgb(0xff, 0x00, 0x00);
            let state = &host.app().settings_dialog.theme_editor;
            assert!(
                !state.popover_open(),
                "valid hex + Return closes the popover"
            );
            assert_eq!(state.picker(ColorField::Background).value(), red);
            assert!(state.recent.contains(&red));
            let focused = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.focused)
                .and_then(|e| e.key);
            assert_eq!(
                focused.as_deref(),
                Some("settings-theme-color-background-button")
            );

            // Reopen, adjust via Hue slider, and confirm via the localized Done button.
            click(&mut host, "settings-theme-color-background-button");
            assert!(host.app().settings_dialog.theme_editor.popover_open());
            host.runtime().update(|_: &mut App, tx| {
                tx.focus("settings-theme-color-background-hue", true);
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::PageUp,
                    mods: Mods::default(),
                },
            );
            idle(&mut host);
            let adjusted = host
                .app()
                .settings_dialog
                .theme_editor
                .picker(ColorField::Background)
                .value();
            assert_ne!(adjusted, red);

            host.runtime().update(|_: &mut App, tx| {
                tx.focus("settings-theme-color-background-done", true);
            });
            idle(&mut host);
            send_key(
                &mut host,
                KeyEvent {
                    key: Key::Enter,
                    mods: Mods::default(),
                },
            );
            idle(&mut host);

            let state = &host.app().settings_dialog.theme_editor;
            assert!(!state.popover_open());
            assert_eq!(state.picker(ColorField::Background).value(), adjusted);
            assert!(state.recent.contains(&adjusted));
            let focused = host
                .runtime()
                .elements()
                .into_iter()
                .find(|e| e.focused)
                .and_then(|e| e.key);
            assert_eq!(
                focused.as_deref(),
                Some("settings-theme-color-background-button")
            );
        },
    );
}

fn assert_delete_dialog_isolated(host: &Offscreen) {
    let tree = host.tree();
    assert!(
        host.elements().iter().any(
            |e| !e.exiting && e.key.as_deref() == Some(strata_components::dialog::BACKDROP_KEY)
        ),
        "full-window modal backdrop must be mounted while Delete this theme? is open"
    );
    assert!(
        view::all(&tree, &|n| {
            n["key"]
                .as_str()
                .is_some_and(|k| k.starts_with("settings-nav-"))
        })
        .is_empty(),
        "background Settings nav buttons must not leak into AccessKit"
    );
    assert!(
        view::all(&tree, &|n| n["key"] == "settings-theme-delete-qa-custom").is_empty(),
        "background theme row Delete button must not leak into AccessKit"
    );
    let delete_buttons = view::all(&tree, &|n| {
        matches!(n["role"].as_str(), Some("button" | "default-button"))
            && view::text(n, "name") == "Delete"
    });
    assert_eq!(
        delete_buttons.len(),
        1,
        "only one Delete button may be exposed in AccessKit while Delete this theme? is open"
    );
    assert_eq!(delete_buttons[0]["key"], DELETE_CONFIRM_KEY);
    assert!(
        has_state(delete_buttons[0], "focused"),
        "Delete confirmation primary button should start focused"
    );
    assert!(
        !view::all(&tree, &|n| view::text(n, "name") == "QA Custom").is_empty(),
        "theme name subtitle should remain accessible inside the confirmation dialog"
    );
}

#[test]
fn delete_confirmation_isolates_settings_a11y_and_confirms_or_dismisses_cleanly() {
    hosted(
        MODULE,
        "delete_confirmation_isolates_settings_a11y_and_confirms_or_dismisses_cleanly",
        |mut host| {
            write_custom_theme_file("qa-custom", "QA Custom", "#336699");
            host.runtime().update(|app: &mut App, _| {
                shell::reload_custom_themes(app);
                app.settings_dialog.theme_query.replace_text("QA Custom");
            });
            open_appearance_settings(&mut host);

            let open_confirm = |host: &mut Offscreen| {
                click(host, "settings-theme-delete-qa-custom");
                assert!(host.app().settings_dialog.theme_editor.confirm_open());
                assert_delete_dialog_isolated(host);
            };

            // Escape, Cancel, Close X, and outside backdrop click all close only the confirm
            // modal, keep Settings open, restore focus inside Settings, and keep the theme file.
            for action in [
                |h: &mut Offscreen| press(h, Key::Escape, Mods::default()),
                |h: &mut Offscreen| click(h, "settings-theme-delete-secondary"),
                |h: &mut Offscreen| click(h, "settings-theme-delete-close"),
                |h: &mut Offscreen| click_at(h, 5.0, 5.0),
            ] {
                open_confirm(&mut host);
                action(&mut host);
                assert!(!host.app().settings_dialog.theme_editor.confirm_open());
                assert!(host.app().settings_dialog.is_open());
                assert_eq!(
                    host.runtime().presented_focus_key(),
                    Some(ADD_THEME_KEY),
                    "dismissing Delete this theme? restores focus inside Settings"
                );
                assert!(themes_directory().join("qa-custom.toml").exists());
            }

            // Re-opening and clicking the unique Delete button removes the custom theme file.
            open_confirm(&mut host);
            let delete_key = view::all(&host.tree(), &|n| {
                matches!(n["role"].as_str(), Some("button" | "default-button"))
                    && view::text(n, "name") == "Delete"
            })[0]["key"]
                .as_str()
                .expect("delete button key")
                .to_owned();
            click(&mut host, &delete_key);
            assert!(
                host.run_until(PATIENCE, |h| {
                    !h.app().settings_dialog.theme_editor.confirm_open()
                        && shell::themes(h.app()).custom_theme("qa-custom").is_none()
                }),
                "activating Delete removes custom theme"
            );
            assert!(host.app().settings_dialog.is_open());
            assert!(!themes_directory().join("qa-custom.toml").exists());
        },
    );
}

fn assert_unique_add_theme_button(host: &Offscreen, expected_key: &str) {
    let tree = host.tree();
    let add_buttons = view::all(&tree, &|n| {
        matches!(n["role"].as_str(), Some("button" | "default-button"))
            && view::text(n, "name") == "Add theme"
    });
    assert_eq!(
        add_buttons.len(),
        1,
        "expected exactly one Add theme button in AccessKit, found {}",
        add_buttons.len()
    );
    assert_eq!(add_buttons[0]["key"], expected_key);
}

fn filter_theme_catalog(host: &mut Offscreen, query: &str) {
    let query = query.to_owned();
    host.runtime().update(move |app: &mut App, _| {
        app.settings_dialog.theme_query.replace_text(query);
    });
    idle(host);
}

fn assert_editor_closed_with_theme(host: &Offscreen, expected_id: &str) {
    let expected_accent = shell::themes(host.app())
        .library()
        .resolve(Some(expected_id))
        .look()
        .kit
        .c
        .bg_accent;
    assert!(!host.app().settings_dialog.theme_editor.is_open());
    assert!(
        view::all(&host.tree(), &|n| n["key"] == EDITOR_PANEL_KEY).is_empty(),
        "theme editor panel must be unmounted after selecting {expected_id}"
    );
    assert!(!shell::saved_previewing(host.app()));
    assert_eq!(shell::preferences(host.app()).theme, expected_id);
    assert_eq!(host.app().look.kit.c.bg_accent, expected_accent);
    assert_unique_add_theme_button(host, ADD_THEME_KEY);
}

#[test]
fn selecting_theme_card_closes_create_and_edit_editors_and_dedupes_add_theme_button() {
    hosted(
        MODULE,
        "selecting_theme_card_closes_create_and_edit_editors_and_dedupes_add_theme_button",
        |mut host| {
            write_custom_theme_file("qa-custom", "QA Custom", "#22aa44");
            host.runtime().update(|app: &mut App, _| {
                shell::reload_custom_themes(app);
            });
            open_appearance_settings(&mut host);
            assert_unique_add_theme_button(&host, ADD_THEME_KEY);

            // Create mode: opening hides footer Add theme so only the editor submit button carries
            // that name; clicking Catppuccin Latte closes the editor and applies Catppuccin Latte.
            click(&mut host, ADD_THEME_KEY);
            assert!(host.app().settings_dialog.theme_editor.is_open());
            assert!(!view::all(&host.tree(), &|n| n["key"] == EDITOR_PANEL_KEY).is_empty());
            assert_unique_add_theme_button(&host, SAVE_KEY);
            set_name(&mut host, "Stale Create Draft");
            set_picker_color(&mut host, ColorField::Accent, Srgba::rgb(0xdd, 0x22, 0x88));
            assert!(shell::saved_previewing(host.app()));

            filter_theme_catalog(&mut host, "Catppuccin Latte");
            click(&mut host, "settings-theme-card-catppuccin-latte");
            assert_editor_closed_with_theme(&host, "catppuccin-latte");

            // Edit mode: footer Add theme remains unique alongside Save changes; clicking another
            // theme card closes the editor and applies the newly clicked theme without reverting.
            filter_theme_catalog(&mut host, "QA Custom");
            click(&mut host, "settings-theme-edit-qa-custom");
            assert!(host.app().settings_dialog.theme_editor.is_open());
            assert!(!view::all(&host.tree(), &|n| n["key"] == EDITOR_PANEL_KEY).is_empty());
            assert_unique_add_theme_button(&host, ADD_THEME_KEY);
            set_picker_color(&mut host, ColorField::Accent, Srgba::rgb(0x11, 0x99, 0xee));
            assert!(shell::saved_previewing(host.app()));

            filter_theme_catalog(&mut host, "Azure Glow");
            click(&mut host, "settings-theme-card-azure-glow");
            assert_editor_closed_with_theme(&host, "azure-glow");
        },
    );
}

#[test]
fn custom_theme_row_buttons_expose_unique_contextual_names_and_concise_tooltips() {
    hosted(
        MODULE,
        "custom_theme_row_buttons_expose_unique_contextual_names_and_concise_tooltips",
        |mut host| {
            let themes = [
                ("sunset-glow", "Sunset Glow", "#dd5533"),
                ("forest-mist", "Forest Mist", "#228855"),
            ];
            for (id, name, accent) in themes {
                write_custom_theme_file(id, name, accent);
            }
            host.runtime().update(|app: &mut App, _| {
                shell::reload_custom_themes(app);
            });
            open_appearance_settings(&mut host);

            let tree = host.tree();
            let mut seen_names = HashSet::new();
            for (id, name, _) in themes {
                for (slug, expected_name, expected_tooltip) in [
                    (
                        "edit",
                        rust_i18n::t!("Edit %{name}", name = name).into_owned(),
                        tr("Edit"),
                    ),
                    (
                        "delete",
                        rust_i18n::t!("Delete %{name}", name = name).into_owned(),
                        tr("Delete"),
                    ),
                ] {
                    let key = format!("settings-theme-{slug}-{id}");
                    let matches = view::all(&tree, &|n| {
                        n["role"] == "button" && view::text(n, "name") == expected_name
                    });
                    assert_eq!(
                        matches.len(),
                        1,
                        "expected unique button named {expected_name:?}"
                    );
                    assert_eq!(matches[0]["key"], key);
                    assert_eq!(
                        element_help(&host, &key).as_deref(),
                        Some(expected_tooltip.as_str()),
                        "tooltip for {key} should stay concise"
                    );
                    assert!(seen_names.insert(expected_name));
                }
            }
            assert_eq!(seen_names.len(), 4);

            for generic in [tr("Edit"), tr("Delete")] {
                assert!(
                    view::all(&tree, &|n| {
                        n["role"] == "button" && view::text(n, "name") == generic
                    })
                    .is_empty(),
                    "generic button name {generic:?} must not appear on custom theme rows"
                );
            }

            // Clicking a row button resolved strictly by its unique accessible name edits that theme.
            filter_theme_catalog(&mut host, "Sunset Glow");
            let edit_name = rust_i18n::t!("Edit %{name}", name = "Sunset Glow").into_owned();
            let edit_key = view::all(&host.tree(), &|n| {
                n["role"] == "button" && view::text(n, "name") == edit_name
            })[0]["key"]
                .as_str()
                .expect("edit button key")
                .to_owned();
            click(&mut host, &edit_key);
            assert_eq!(
                host.app().settings_dialog.theme_editor.name.text,
                "Sunset Glow"
            );
        },
    );
}

fn click_visible(host: &mut Offscreen, key: &str) {
    let rect = node_bounds(&host.tree(), key).expect("visible target bounds");
    click_at(host, rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
}

fn assert_in_pane_y(pane: [f32; 4], rect: [f32; 4], label: &str) {
    let (pane_top, pane_bottom) = (pane[1], pane[1] + pane[3]);
    let (top, bottom) = (rect[1], rect[1] + rect[3]);
    assert!(
        rect[3] > 0.0 && top >= pane_top - 0.5 && bottom <= pane_bottom + 0.5,
        "{label} ({top:.1}..{bottom:.1}) must lie inside settings-page ({pane_top:.1}..{pane_bottom:.1})"
    );
}

fn focused_name_bounds(host: &Offscreen) -> [f32; 4] {
    let tree = host.tree();
    let inputs = view::all(&tree, &|n| {
        n["role"] == "text-input" && view::text(n, "name") == "Theme name"
    });
    assert_eq!(inputs.len(), 1, "expected one Theme name text-input");
    assert!(
        has_state(inputs[0], "focused"),
        "Theme name must be focused"
    );
    let b = &inputs[0]["bounds"];
    #[expect(clippy::cast_possible_truncation, reason = "window points")]
    [
        b[0].as_f64().expect("x") as f32,
        b[1].as_f64().expect("y") as f32,
        b[2].as_f64().expect("w") as f32,
        b[3].as_f64().expect("h") as f32,
    ]
}

fn assert_editor_revealed(host: &Offscreen, check_full_panel: bool, context: &str) {
    let tree = host.tree();
    let pane = node_bounds(&tree, PAGE_SCROLL).expect("settings-page bounds");
    let panel = node_bounds(&tree, EDITOR_PANEL_KEY).expect("editor panel bounds");
    let heading = node_bounds(&tree, EDITOR_HEADING_KEY).expect("editor heading bounds");
    let name = focused_name_bounds(host);
    let save = node_bounds(&tree, SAVE_KEY).expect("editor save bounds");
    assert_in_pane_y(pane, heading, &format!("{context}: heading"));
    assert_in_pane_y(pane, name, &format!("{context}: Theme name"));
    if check_full_panel {
        assert_in_pane_y(pane, panel, &format!("{context}: editor panel"));
        assert_in_pane_y(pane, save, &format!("{context}: save button"));
    } else {
        assert!(
            panel[3] > pane[3],
            "{context}: panel must exceed short viewport"
        );
    }
}

#[test]
fn opening_theme_editor_scrolls_into_view_for_create_edit_short_viewport_and_keeps_user_scroll() {
    hosted(
        MODULE,
        "opening_theme_editor_scrolls_into_view_for_create_edit_short_viewport_and_keeps_user_scroll",
        |mut host| {
            write_custom_theme_file("qa-custom", "QA Custom", "#22aa44");
            host.runtime()
                .update(|app: &mut App, _| _ = shell::reload_custom_themes(app));
            resize_window(&mut host, (1300.0, 760.0));
            open_appearance_settings(&mut host);

            // Create mode at 1300x760: clicking Add theme scrolls the full editor into view.
            assert_eq!(host.app().settings_dialog.page_bar.pos().offset[1], 0.0);
            click_visible(&mut host, ADD_THEME_KEY);
            let revealed_y = host.app().settings_dialog.page_bar.pos().offset[1];
            assert!(revealed_y > 0.0, "Add theme must scroll settings-page");
            assert_editor_revealed(&host, true, "Add theme at 1300x760");

            // User wheel scrolling afterward is preserved and never snapped back on later frames.
            let pane = node_bounds(&host.tree(), PAGE_SCROLL).expect("settings-page bounds");
            host.runtime()
                .wheel(pane[0] + pane[2] / 2.0, pane[1] + pane[3] / 2.0, 200.0);
            idle(&mut host);
            let scrolled_y = host.app().settings_dialog.page_bar.pos().offset[1];
            assert!(
                scrolled_y < revealed_y - 10.0,
                "user wheel scroll must move upward"
            );
            for _ in 0..4 {
                host.runtime().frame(0.016);
            }
            idle(&mut host);
            assert!(
                (host.app().settings_dialog.page_bar.pos().offset[1] - scrolled_y).abs() < 1.0,
                "later frames must not snap scroll back after user scrolls"
            );

            // Edit mode at 1300x760: clicking Edit on a custom theme row also scrolls into view.
            host.runtime().update(|app, tx| {
                dismiss(app, tx);
                tx.scroll_to_instant(PAGE_SCROLL, 0.0, 0.0);
            });
            idle(&mut host);
            filter_theme_catalog(&mut host, "QA Custom");
            assert_eq!(host.app().settings_dialog.page_bar.pos().offset[1], 0.0);
            click_visible(&mut host, "settings-theme-edit-qa-custom");
            assert!(
                host.app().settings_dialog.page_bar.pos().offset[1] > 0.0,
                "Edit theme must scroll settings-page"
            );
            assert_editor_revealed(&host, true, "Edit theme at 1300x760");

            // Short viewport (< editor height): opening reveals heading + Theme name without
            // pushing them above the top edge of settings-page.
            host.runtime().update(dismiss);
            idle(&mut host);
            filter_theme_catalog(&mut host, "");
            resize_window(&mut host, (1300.0, 380.0));
            click(&mut host, ADD_THEME_KEY);
            assert_editor_revealed(&host, false, "Add theme on short 1300x380 viewport");
        },
    );
}

fn first_bundled_card_bounds(host: &Offscreen) -> [f32; 4] {
    let first_id = shell::themes(host.app())
        .library()
        .themes()
        .iter()
        .find(|t| t.source != Source::Custom)
        .expect("bundled theme")
        .id
        .clone();
    node_bounds(&host.tree(), &format!("settings-theme-card-{first_id}"))
        .expect("first bundled theme card bounds")
}

#[test]
fn custom_themes_appear_above_builtin_themes_and_reveal_on_save() {
    hosted(
        MODULE,
        "custom_themes_appear_above_builtin_themes_and_reveal_on_save",
        |mut host| {
            resize_window(&mut host, (1300.0, 760.0));
            open_appearance_settings(&mut host);

            // Without custom themes, neither section heading is rendered.
            let tree = host.tree();
            assert!(node_bounds(&tree, YOUR_THEMES_HEADING_KEY).is_none());
            assert!(node_bounds(&tree, BUILTIN_THEMES_HEADING_KEY).is_none());

            // Scroll the catalog well past the top before saving a new custom theme.
            host.runtime().update(|_, tx| {
                tx.scroll_to_instant(THEME_CATALOG_SCROLL_KEY, 0.0, 1200.0);
            });
            idle(&mut host);
            assert!(
                host.app().settings_dialog.theme_bar.pos().offset[1] > 500.0,
                "catalog must be scrolled away from the top before saving"
            );

            // Opening Add theme scrolls the outer settings page down to the editor panel.
            click_visible(&mut host, ADD_THEME_KEY);
            assert!(
                host.app().settings_dialog.page_bar.pos().offset[1] > 0.0,
                "Add theme must scroll outer settings-page down to the editor"
            );

            // Saving a new custom theme places "Your themes" above "Built-in themes" and
            // reveals both the heading and saved row inside both inner and outer scroll viewports.
            set_name(&mut host, "QA Custom");
            host.runtime().update(save);
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).custom_theme("qa-custom").is_some()
                    && !h.app().settings_dialog.theme_editor.is_open()
            }));
            idle(&mut host);

            let tree = host.tree();
            let page_pane = node_bounds(&tree, PAGE_SCROLL).expect("settings-page bounds");
            let viewport =
                node_bounds(&tree, THEME_CATALOG_SCROLL_KEY).expect("theme catalog scroll");
            let your_heading =
                node_bounds(&tree, YOUR_THEMES_HEADING_KEY).expect("Your themes heading");
            let custom_row = node_bounds(&tree, "settings-theme-custom-row-qa-custom")
                .expect("saved custom theme row");
            let builtin_heading =
                node_bounds(&tree, BUILTIN_THEMES_HEADING_KEY).expect("Built-in themes heading");
            let first_bundled = first_bundled_card_bounds(&host);

            assert!(
                your_heading[1] < custom_row[1]
                    && custom_row[1] < builtin_heading[1]
                    && builtin_heading[1] < first_bundled[1],
                "Your themes ({:.1}) and custom row ({:.1}) must sit above Built-in themes ({:.1}) and bundled cards ({:.1})",
                your_heading[1],
                custom_row[1],
                builtin_heading[1],
                first_bundled[1]
            );
            assert_in_pane_y(viewport, your_heading, "Your themes heading in catalog");
            assert_in_pane_y(viewport, custom_row, "saved custom theme row in catalog");
            assert_in_pane_y(
                page_pane,
                your_heading,
                "Your themes heading in settings-page",
            );
            assert_in_pane_y(
                page_pane,
                custom_row,
                "saved custom theme row in settings-page",
            );

            // Filtering to only custom themes omits the empty Built-in themes heading.
            filter_theme_catalog(&mut host, "QA Custom");
            let tree = host.tree();
            assert!(node_bounds(&tree, YOUR_THEMES_HEADING_KEY).is_some());
            assert!(node_bounds(&tree, BUILTIN_THEMES_HEADING_KEY).is_none());

            // Filtering to only built-in themes while custom themes exist omits both headings.
            filter_theme_catalog(&mut host, "Tokyo Night");
            let tree = host.tree();
            assert!(node_bounds(&tree, YOUR_THEMES_HEADING_KEY).is_none());
            assert!(node_bounds(&tree, BUILTIN_THEMES_HEADING_KEY).is_none());
            assert!(node_bounds(&tree, "settings-theme-card-tokyo-night").is_some());

            // Deleting the last custom theme removes both headings again.
            filter_theme_catalog(&mut host, "");
            host.runtime().update(|app, tx| {
                ask_delete(app, "qa-custom".to_owned(), "QA Custom".to_owned(), tx);
                confirm_delete(app, tx);
            });
            assert!(host.run_until(PATIENCE, |h| {
                shell::themes(h.app()).custom_theme("qa-custom").is_none()
            }));
            idle(&mut host);
            let tree = host.tree();
            assert!(node_bounds(&tree, YOUR_THEMES_HEADING_KEY).is_none());
            assert!(node_bounds(&tree, BUILTIN_THEMES_HEADING_KEY).is_none());
        },
    );
}

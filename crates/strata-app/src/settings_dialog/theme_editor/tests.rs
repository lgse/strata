// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::symlink};

use rune::{Key, KeyEvent, Mods};
use rune_kit::syntax::Syntax;
use strata_components::controls::color_picker::Srgba;
use strata_core::{i18n::tr, storage::writer};
use strata_desktop::settings::{TextSize, settings_path};
use strata_kit::theme::{DEFAULT_ID, Rgba8, Source, parse_custom};

use super::{
    ADD_THEME_KEY, CANCEL_KEY, ColorField, DELETE_CONFIRM_KEY, EditorError, NAME_KEY, SAVE_KEY,
    ThemeEditorState, ask_delete, confirm_delete, finish_save, on_color_change, open_create,
    open_edit, save,
};
use crate::{
    App,
    host::offscreen::Offscreen,
    settings_dialog::{
        PageId,
        appearance_page::{BUILTIN_THEMES_HEADING_KEY, YOUR_THEMES_HEADING_KEY},
        close_settings, dismiss_settings_or_notice, open_settings_tx,
        tests::{click, element_help, node_bounds, press, resize_window},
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

fn run(name: &str, f: impl FnOnce(Offscreen)) {
    hosted(MODULE, name, f);
}

fn in_proc(name: &str, f: impl FnOnce()) {
    in_own_process(&format!("{MODULE}::{name}"), &[], f);
}

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}

fn te(h: &Offscreen) -> &ThemeEditorState {
    &h.app().settings_dialog.theme_editor
}

fn open_appearance(h: &mut Offscreen) {
    h.runtime().update(|a: &mut App, tx| {
        a.settings_dialog.set_page(PageId::Appearance);
        open_settings_tx(a, tx);
    });
    idle(h);
}

fn set_color(h: &mut Offscreen, field: ColorField, color: Srgba) {
    h.runtime().update(move |a: &mut App, tx| {
        a.settings_dialog.theme_editor.pickers[field.index()].set_value(color);
        on_color_change(a, tx);
    });
    idle(h);
}

fn set_name(h: &mut Offscreen, text: &str) {
    let text = text.to_owned();
    h.runtime().update(move |a: &mut App, _| {
        a.settings_dialog.theme_editor.name.replace_text(text);
        a.settings_dialog.theme_editor.error = None;
    });
    idle(h);
}

fn write_theme(id: &str, name: &str, accent: &str) {
    let dir = themes_directory();
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join(format!("{id}.toml")),
        format!("name = \"{name}\"\nbackground = \"#101820\"\nsurface = \"#182430\"\ntext = \"#e0ebf5\"\naccent = \"{accent}\"\ndanger = \"#e5484d\"\nmuted = \"#223344\"\nhighlight = \"#2a4055\"\nborder = \"#354d66\"\ndim_text = \"#8899aa\"\n"),
    )
    .unwrap();
}

fn two_windows(settings_toml: &str, f: impl FnOnce(Offscreen, Offscreen)) {
    let p = settings_path();
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, settings_toml).unwrap();
    let ui = UiThread::claim().unwrap();
    let first = Offscreen::new(ui, startup::load_settings());
    let second = Offscreen::new(ui, shell::share_settings(first.app()));
    f(first, second);
}

fn filter_catalog(h: &mut Offscreen, q: &str) {
    let q = q.to_owned();
    h.runtime()
        .update(move |a: &mut App, _| a.settings_dialog.theme_query.replace_text(q));
    idle(h);
}

#[test]
fn slugify_unique_id_and_toml_round_trip_follow_rules() {
    let name = |raw: &str| ThemeName::parse(raw).unwrap();
    assert_eq!(custom::slugify(&name("  Tokyo -- Night!  ")), "tokyo-night");
    assert_eq!(
        custom::custom_theme_id(&name("日本語"), |_| false),
        "custom-theme"
    );
    assert_eq!(
        custom::custom_theme_id(&name("Dracula"), |id| id == "dracula" || id == "dracula-2"),
        "dracula-3"
    );

    for bad in ["", ".", "..", "a/b", "a\\b", "bad\0id"] {
        assert!(
            custom::save_error_text(&CustomThemeId::parse(bad).unwrap_err())
                .starts_with("Could not save the theme:")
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
    let tricky = "Midnight \"Pro\" \\ 日本語";
    let toml = custom::format_custom_theme_toml(&ThemeDraft {
        name: name(tricky),
        colors,
    });
    let parsed = parse_custom("midnight-pro", &toml).unwrap();
    assert_eq!(
        (parsed.name.as_str(), parsed.colors.background),
        (tricky, colors.background)
    );
    assert!(parsed.colors.syntax.keyword.is_some());
}

#[test]
fn add_theme_previews_live_across_windows_cancels_cleanly_and_saves() {
    in_proc(
        "add_theme_previews_live_across_windows_cancels_cleanly_and_saves",
        || {
            two_windows(
                "mode = \"theme\"\ntheme = \"azure-glow\"\n",
                |mut first, mut second| {
                    let (orig_acc, orig_str) = (
                        first.app().look.kit.c.bg_accent,
                        first.app().look.syntax.color(Syntax::String),
                    );
                    open_appearance(&mut first);
                    click(&mut first, ADD_THEME_KEY);

                    let (p_acc, p_syn) =
                        (Srgba::rgb(0x13, 0x57, 0x9b), Srgba::rgb(0x4a, 0x9e, 0xff));
                    set_color(&mut first, ColorField::Accent, p_acc);
                    set_color(&mut first, ColorField::SyntaxString, p_syn);
                    let (w_acc, w_syn) = (
                        Rgba8::rgb(0x13, 0x57, 0x9b).color(),
                        Rgba8::rgb(0x4a, 0x9e, 0xff).color(),
                    );
                    assert_eq!(
                        (
                            first.app().look.kit.c.bg_accent,
                            first.app().look.syntax.color(Syntax::String)
                        ),
                        (w_acc, w_syn)
                    );
                    wait(&mut second, |h| {
                        h.app().look.kit.c.bg_accent == w_acc
                            && h.app().look.syntax.color(Syntax::String) == w_syn
                    });

                    // Preview survives text_size change; Cancel discards preview across windows.
                    first.runtime().update(|a: &mut App, tx| {
                        shell::saved(a).change(|s| s.text_size = TextSize::new(16));
                        shell::follow_look_tx(a, tx);
                    });
                    assert_eq!(first.app().look.kit.c.bg_accent, w_acc);
                    click(&mut first, CANCEL_KEY);
                    assert!(
                        !te(&first).is_open()
                            && first.app().look.kit.c.bg_accent == orig_acc
                            && first.app().look.syntax.color(Syntax::String) == orig_str
                    );
                    wait(&mut second, |h| h.app().look.kit.c.bg_accent == orig_acc);

                    // Reopen, edit, save -> applies & persists across windows.
                    click(&mut first, ADD_THEME_KEY);
                    set_color(&mut first, ColorField::Accent, p_acc);
                    set_color(&mut first, ColorField::SyntaxKeyword, p_syn);
                    set_name(&mut first, "Ocean Blue");
                    click(&mut first, SAVE_KEY);
                    wait(&mut first, |h| {
                        !te(h).is_open() && shell::preferences(h.app()).theme == "ocean-blue"
                    });
                    wait(&mut second, |h| {
                        shell::preferences(h.app()).theme == "ocean-blue"
                            && h.app().look.kit.c.bg_accent == w_acc
                    });
                    let parsed = parse_custom(
                        "ocean-blue",
                        &fs::read_to_string(themes_directory().join("ocean-blue.toml")).unwrap(),
                    )
                    .unwrap();
                    assert_eq!(
                        (parsed.colors.accent, parsed.colors.syntax.keyword),
                        (
                            Rgba8::rgb(0x13, 0x57, 0x9b),
                            Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
                        )
                    );
                },
            );
        },
    );
}

#[test]
fn validation_hashless_hex_and_color_picker_confirm_and_cancel() {
    run(
        "validation_hashless_hex_and_color_picker_confirm_and_cancel",
        |mut host| {
            open_appearance(&mut host);
            click(&mut host, ADD_THEME_KEY);

            set_name(&mut host, "   ");
            click(&mut host, SAVE_KEY);
            assert_eq!(
                te(&host).error,
                Some(EditorError::Name("Enter a theme name".into()))
            );
            assert!(!themes_directory().exists());

            set_name(&mut host, "Hashless Theme");
            host.runtime().update(|a: &mut App, _| {
                let p = &mut a.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
                p.edit_mut().replace_text("#not-a-color");
                p.edited();
            });
            idle(&mut host);
            click(&mut host, SAVE_KEY);
            assert_eq!(
                te(&host).error,
                Some(EditorError::Other(
                    "Every color must be a valid CSS color".into()
                ))
            );

            // Escape cancels color picker popover without committing; hex Return commits & records recent.
            let opening = te(&host).picker(ColorField::Accent).value();
            click(&mut host, "settings-theme-color-accent-button");
            set_color(&mut host, ColorField::Accent, Srgba::rgb(0xee, 0x22, 0x77));
            host.runtime().update(dismiss_settings_or_notice);
            idle(&mut host);
            assert!(
                !te(&host).popover_open()
                    && te(&host).is_open()
                    && te(&host).picker(ColorField::Accent).value() == opening
            );

            click(&mut host, "settings-theme-color-background-button");
            host.runtime()
                .update(|_: &mut App, tx| tx.focus("settings-theme-color-background-hex", true));
            idle(&mut host);
            press(
                &mut host,
                Key::Command('a'),
                Mods {
                    ctrl: true,
                    ..Mods::default()
                },
            );
            press(&mut host, Key::Text("#ff0000".into()), Mods::default());
            press(&mut host, Key::Enter, Mods::default());
            let red = Srgba::rgb(0xff, 0x00, 0x00);
            assert!(
                !te(&host).popover_open()
                    && te(&host).picker(ColorField::Background).value() == red
                    && te(&host).recent.contains(&red)
            );

            // Hashless hex commits and clamps syntax alpha to opaque.
            host.runtime().update(|a: &mut App, _| {
                let acc = &mut a.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
                acc.edit_mut().replace_text("ff00aa");
                acc.edited();
                let kw =
                    &mut a.settings_dialog.theme_editor.pickers[ColorField::SyntaxKeyword.index()];
                kw.edit_mut().replace_text("11223380");
                kw.edited();
            });
            idle(&mut host);
            click(&mut host, SAVE_KEY);
            wait(&mut host, |h| {
                shell::preferences(h.app()).theme == "hashless-theme"
            });
            let parsed = parse_custom(
                "hashless-theme",
                &fs::read_to_string(themes_directory().join("hashless-theme.toml")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                (parsed.colors.accent, parsed.colors.syntax.keyword),
                (
                    Rgba8::rgb(0xff, 0x00, 0xaa),
                    Some(Rgba8::rgb(0x11, 0x22, 0x33))
                )
            );
        },
    );
}

#[test]
fn saving_editing_and_deleting_respect_symlinks_non_ascii_and_bundled_overrides() {
    in_proc(
        "saving_editing_and_deleting_respect_symlinks_non_ascii_and_bundled_overrides",
        || {
            let dir = themes_directory();
            let dotfiles = dir.parent().unwrap().join("dotfiles");
            fs::create_dir_all(&dir).unwrap();
            fs::create_dir_all(&dotfiles).unwrap();
            fs::write(dir.join("ocean-blue.toml"), "not valid toml").unwrap();
            symlink(dotfiles.join("missing.toml"), dir.join("ocean-blue-2.toml")).unwrap();
            write_theme("my-theme", "My Theme", "#22aa44");
            write_theme("dracula", "Custom Dracula", "#010203");
            let (target, link) = (
                dotfiles.join("linked-theme.toml"),
                dir.join("linked-theme.toml"),
            );
            fs::copy(dir.join("my-theme.toml"), &target).unwrap();
            symlink(&target, &link).unwrap();

            two_windows(
                "mode = \"theme\"\ntheme = \"my-theme\"\n",
                |mut first, mut second| {
                    open_appearance(&mut first);

                    // Saving new themes avoids existing files & symlinks and supports non-ASCII names.
                    first.runtime().update(open_create);
                    set_name(&mut first, "Ocean Blue");
                    first.runtime().update(save);
                    wait(&mut first, |h| {
                        shell::preferences(h.app()).theme == "ocean-blue-3"
                    });
                    assert_eq!(
                        fs::read_to_string(dir.join("ocean-blue.toml")).unwrap(),
                        "not valid toml"
                    );
                    assert_eq!(
                        fs::read_link(dir.join("ocean-blue-2.toml")).unwrap(),
                        dotfiles.join("missing.toml")
                    );

                    first.runtime().update(open_create);
                    set_name(&mut first, "日本語");
                    first.runtime().update(save);
                    wait(&mut first, |h| {
                        shell::preferences(h.app()).theme == "custom-theme"
                    });

                    // Edit custom theme propagates; deleting active falls back to DEFAULT_ID.
                    first.runtime().update(|a, tx| {
                        shell::saved(a).change(|s| s.theme = "my-theme".into());
                        shell::follow_look_tx(a, tx);
                        open_edit(a, "my-theme", tx);
                    });
                    idle(&mut first);
                    set_name(&mut first, "My Edited Theme");
                    set_color(&mut first, ColorField::Accent, Srgba::rgb(0xaa, 0x33, 0xcc));
                    first.runtime().update(save);
                    let expected = Rgba8::rgb(0xaa, 0x33, 0xcc).color();
                    for h in [&mut first, &mut second] {
                        wait(h, |h| {
                            h.app().look.kit.c.bg_accent == expected
                                && shell::themes(h.app())
                                    .custom_theme("my-theme")
                                    .is_some_and(|t| t.name == "My Edited Theme")
                        });
                    }
                    first.runtime().update(|a, tx| {
                        ask_delete(a, "my-theme".into(), "My Edited Theme".into(), tx)
                    });
                    idle(&mut first);
                    click(&mut first, DELETE_CONFIRM_KEY);
                    for h in [&mut first, &mut second] {
                        wait(h, |h| {
                            shell::preferences(h.app()).theme == DEFAULT_ID
                                && shell::themes(h.app()).custom_theme("my-theme").is_none()
                        });
                    }

                    // Deleting bundled override restores bundled Dracula.
                    first.runtime().update(|a, tx| {
                        shell::saved(a).change(|s| s.theme = "dracula".into());
                        shell::follow_look_tx(a, tx);
                        ask_delete(a, "dracula".into(), "Custom Dracula".into(), tx);
                        confirm_delete(a, tx);
                    });
                    wait(&mut first, |h| {
                        shell::themes(h.app())
                            .resolved_theme(shell::preferences(h.app()))
                            .source
                            == Source::Bundled
                    });

                    // Editing symlinked theme updates dotfile; deleting removes link keeping dotfile.
                    first
                        .runtime()
                        .update(|a, tx| open_edit(a, "linked-theme", tx));
                    set_name(&mut first, "Linked Updated");
                    first.runtime().update(save);
                    wait(&mut first, |h| {
                        shell::themes(h.app())
                            .custom_theme("linked-theme")
                            .is_some_and(|t| t.name == "Linked Updated")
                    });
                    assert!(
                        fs::read_link(&link).unwrap() == target
                            && fs::read_to_string(&target)
                                .unwrap()
                                .contains("Linked Updated")
                    );
                    first.runtime().update(|a, tx| {
                        ask_delete(a, "linked-theme".into(), "Linked Updated".into(), tx);
                        confirm_delete(a, tx);
                    });
                    wait(&mut first, |h| {
                        shell::themes(h.app())
                            .custom_theme("linked-theme")
                            .is_none()
                    });
                    assert!(fs::symlink_metadata(&link).is_err() && target.is_file());
                },
            );
        },
    );
}

#[test]
fn multi_window_preview_ownership_mode_switches_and_omarchy_precedence() {
    in_proc(
        "multi_window_preview_ownership_mode_switches_and_omarchy_precedence",
        || {
            let omarchy = crate::launch::home_directory().join(".local/state/omarchy/current");
            fs::create_dir_all(omarchy.join("theme")).unwrap();
            fs::write(omarchy.join("theme.name"), "test-omarchy\n").unwrap();
            fs::write(
                omarchy.join("theme/colors.toml"),
                "background = \"#0b1020\"\nforeground = \"#eef4ff\"\naccent = \"#44dd88\"\n",
            )
            .unwrap();

            two_windows(
                "mode = \"theme\"\ntheme = \"catppuccin-mocha\"\n",
                |mut first, mut second| {
                    shell::themes(first.app())
                        .system_appearance()
                        .set_portal_scheme(ColorScheme::PreferLight);
                    wait(&mut first, |h| shell::themes(h.app()).system_available());

                    open_appearance(&mut first);
                    open_appearance(&mut second);
                    first.runtime().update(open_create);
                    second.runtime().update(open_create);

                    // Window 2 supersedes Window 1; closing Window 1 keeps Window 2's preview; System & Omarchy switches clear it.
                    set_color(&mut first, ColorField::Accent, Srgba::rgb(0x11, 0x66, 0xaa));
                    set_color(
                        &mut second,
                        ColorField::Accent,
                        Srgba::rgb(0xcc, 0x44, 0x22),
                    );
                    wait(&mut first, |h| {
                        h.app().look.kit.c.bg_accent == Rgba8::rgb(0xcc, 0x44, 0x22).color()
                    });
                    first.runtime().update(|a, _| close_settings(a));
                    idle(&mut first);
                    assert!(shell::saved_previewing(second.app()));

                    open_appearance(&mut first);
                    click(&mut first, "settings-switch-system-light-dark-mode");
                    let latte = shell::themes(first.app())
                        .library()
                        .resolve(Some("catppuccin-latte"))
                        .look()
                        .kit
                        .c
                        .bg_accent;
                    wait(&mut second, |h| {
                        !shell::saved_previewing(h.app()) && h.app().look.kit.c.bg_accent == latte
                    });

                    first.runtime().update(open_create);
                    set_color(&mut first, ColorField::Accent, Srgba::rgb(0xde, 0x11, 0x99));
                    wait(&mut second, |h| shell::saved_previewing(h.app()));
                    click(&mut second, "settings-switch-omarchy");
                    let om_acc = Rgba8::rgb(0x44, 0xdd, 0x88).color();
                    wait(&mut first, |h| {
                        !shell::saved_previewing(h.app()) && h.app().look.kit.c.bg_accent == om_acc
                    });

                    // Omarchy overrides build_look preview until Omarchy disappears; dropping preview owner restores survivor.
                    let mut ptheme = shell::themes(first.app())
                        .library()
                        .resolve(Some("azure-glow"))
                        .clone();
                    ptheme.colors.accent = Rgba8::rgb(0xde, 0x11, 0x99);
                    let build_acc = |h: &Offscreen| {
                        shell::themes(h.app())
                            .build_look(
                                shell::preferences(h.app()),
                                LookContext {
                                    transparency: shell::transparency(h.app()),
                                    animations_allowed: false,
                                    system_reduced_motion: false,
                                    window_active: true,
                                    text_scale: shell::text_scale(h.app()),
                                    preview: Some(&ptheme),
                                },
                            )
                            .kit
                            .c
                            .bg_accent
                    };
                    assert_eq!(build_acc(&first), om_acc);
                    fs::remove_dir_all(
                        crate::launch::home_directory().join(".local/state/omarchy"),
                    )
                    .unwrap();
                    first
                        .runtime()
                        .update(|a: &mut App, _| assert!(shell::reload_omarchy(a)));
                    idle(&mut first);
                    assert_eq!(build_acc(&first), Rgba8::rgb(0xde, 0x11, 0x99).color());

                    first.runtime().update(|a: &mut App, tx| {
                        shell::saved(a).change(|s| s.mode = "theme".into());
                        shell::follow_look_tx(a, tx);
                    });
                    let base_acc = first.app().look.kit.c.bg_accent;
                    second.runtime().update(open_create);
                    set_color(
                        &mut second,
                        ColorField::Accent,
                        Srgba::rgb(0xaa, 0x55, 0x11),
                    );
                    wait(&mut first, |h| shell::saved_previewing(h.app()));
                    drop(second);
                    wait(&mut first, |h| {
                        !shell::saved_previewing(h.app())
                            && h.app().look.kit.c.bg_accent == base_acc
                    });
                    writer::settle();
                },
            );
        },
    );
}

#[test]
fn ime_composition_stale_save_catalog_a11y_and_delete_isolation() {
    in_proc(
        "ime_composition_stale_save_catalog_a11y_and_delete_isolation",
        || {
            let p = settings_path();
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "mode = \"theme\"\ntheme = \"azure-glow\"\n[keymap.default]\nescape = [\"Escape\", \"<Control>bracketleft\"]\n").unwrap();
            let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
            resize_window(&mut host, (1300.0, 760.0));
            open_appearance(&mut host);

            assert!(node_bounds(&host.tree(), YOUR_THEMES_HEADING_KEY).is_none());
            click(&mut host, ADD_THEME_KEY);
            let stale_gen = te(&host).save_generation;
            let initial_theme = shell::preferences(host.app()).theme.clone();

            // Only one "Add theme" button exists in AccessKit while editor is open.
            let add_tree = host.tree();
            let add_btns = view::all(&add_tree, &|n| {
                matches!(n["role"].as_str(), Some("button" | "default-button"))
                    && view::text(n, "name") == "Add theme"
            });
            assert_eq!(
                (add_btns.len(), add_btns[0]["key"].as_str()),
                (1, Some(SAVE_KEY))
            );

            // IME preedit blocks Enter & Escape; clearing allows Ctrl+[ escape alias.
            host.runtime()
                .update(|_: &mut App, tx| tx.focus(NAME_KEY, true));
            idle(&mut host);
            host.runtime()
                .ime(rune::Ime::Preedit("あ".into(), Some((0, 3)), Vec::new()));
            idle(&mut host);
            for key in [Key::Enter, Key::Escape] {
                send_key(
                    &mut host,
                    KeyEvent {
                        key,
                        mods: Mods::default(),
                    },
                );
                idle(&mut host);
                assert!(te(&host).is_open());
            }
            host.runtime()
                .ime(rune::Ime::Preedit(String::new(), None, Vec::new()));
            idle(&mut host);
            press(
                &mut host,
                Key::Command('['),
                Mods {
                    ctrl: true,
                    cmd: true,
                    ..Mods::default()
                },
            );
            assert!(!te(&host).is_open());

            // Stale async save (Ok & Err) never clobbers a fresh draft.
            host.runtime().update(open_create);
            set_name(&mut host, "Sunset Glow");
            write_theme("stale-theme", "Stale Theme", "#12aa88");
            host.runtime().update(move |a, tx| {
                finish_save(a, stale_gen, Ok("stale-theme".into()), tx);
            });
            host.runtime().update(move |a, tx| {
                finish_save(a, stale_gen, Err(std::io::Error::other("stale")), tx);
            });
            idle(&mut host);
            assert_eq!(
                (
                    te(&host).name.text.as_str(),
                    shell::preferences(host.app()).theme.as_str()
                ),
                ("Sunset Glow", initial_theme.as_str())
            );
            assert!(te(&host).error.is_none());

            // Saving mounts "Your themes" above built-in themes with unique a11y labels; card click closes editor.
            host.runtime().update(save);
            wait(&mut host, |h| {
                shell::themes(h.app()).custom_theme("sunset-glow").is_some() && !te(h).is_open()
            });
            idle(&mut host);
            let t = host.tree();
            assert!(
                node_bounds(&t, YOUR_THEMES_HEADING_KEY).unwrap()[1]
                    < node_bounds(&t, BUILTIN_THEMES_HEADING_KEY).unwrap()[1]
            );
            assert_eq!(
                element_help(&host, "settings-theme-delete-sunset-glow").as_deref(),
                Some(tr("Delete").as_str())
            );

            click(&mut host, ADD_THEME_KEY);
            set_color(&mut host, ColorField::Accent, Srgba::rgb(0xdd, 0x22, 0x88));
            filter_catalog(&mut host, "Catppuccin Latte");
            click(&mut host, "settings-theme-card-catppuccin-latte");
            assert!(
                !te(&host).is_open()
                    && !shell::saved_previewing(host.app())
                    && shell::preferences(host.app()).theme == "catppuccin-latte"
            );

            // Delete confirmation isolates Settings a11y, restores focus on cancel, and deletes on confirm.
            filter_catalog(&mut host, "Sunset Glow");
            click(&mut host, "settings-theme-delete-sunset-glow");
            let t = host.tree();
            assert!(
                view::all(&t, &|n| n["key"]
                    .as_str()
                    .is_some_and(|k| k.starts_with("settings-nav-")))
                .is_empty()
            );
            press(&mut host, Key::Escape, Mods::default());
            assert!(
                !te(&host).confirm_open()
                    && host.runtime().presented_focus_key() == Some(ADD_THEME_KEY)
                    && themes_directory().join("sunset-glow.toml").exists()
            );
            click(&mut host, "settings-theme-delete-sunset-glow");
            click(&mut host, DELETE_CONFIRM_KEY);
            wait(&mut host, |h| {
                shell::themes(h.app()).custom_theme("sunset-glow").is_none()
            });
            assert!(!themes_directory().join("sunset-glow.toml").exists());
        },
    );
}

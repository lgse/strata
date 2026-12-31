// SPDX-License-Identifier: MIT

use std::{fs, os::unix::fs::symlink};

use rune::{Key, KeyEvent, Mods, Tx};
use rune_kit::syntax::Syntax;
use strata_components::controls::color_picker::Srgba;
use strata_core::storage::writer;
use strata_desktop::settings::settings_path;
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
        PageId, close_settings, dismiss_settings_or_notice, open_settings_tx,
        tests::{assert_keyboard_stepped_aside, click, press, resize_window},
    },
    shell,
    startup::{self, UiThread},
    test_support::{
        PATIENCE, hosted, in_own_process, send_key,
        view::{self, idle},
    },
    theme::{
        ColorScheme,
        custom::{self, CustomThemeId, ThemeDraft, ThemeName},
        themes_directory,
    },
};

const MODULE: &str = "settings_dialog::theme_editor::tests";

fn wait(h: &mut Offscreen, f: impl Fn(&Offscreen) -> bool) {
    assert!(h.run_until(PATIENCE, f));
}
fn upd(h: &mut Offscreen, f: impl FnOnce(&mut App, &mut Tx)) {
    h.runtime().update(f);
    idle(h);
}
fn te(h: &Offscreen) -> &ThemeEditorState {
    &h.app().settings_dialog.theme_editor
}
fn accent(h: &Offscreen) -> rune::Color {
    h.app().look.kit.c.bg_accent
}
fn open_appearance(h: &mut Offscreen) {
    upd(h, |a, tx| {
        a.settings_dialog.set_page(PageId::Appearance);
        open_settings_tx(a, tx);
    });
}
fn set_color(h: &mut Offscreen, field: ColorField, color: Srgba) {
    upd(h, move |a, tx| {
        a.settings_dialog.theme_editor.pickers[field.index()].set_value(color);
        on_color_change(a, tx);
    });
}
fn set_name(h: &mut Offscreen, text: &str) {
    let text = text.to_owned();
    upd(h, move |a, _| {
        a.settings_dialog.theme_editor.name.replace_text(text);
        a.settings_dialog.theme_editor.error = None;
    });
}
fn write_theme(id: &str, name: &str, accent: &str) {
    let dir = themes_directory();
    fs::create_dir_all(&dir).unwrap();
    let body = format!(
        "name = \"{name}\"\nbackground = \"#101820\"\nsurface = \"#182430\"\ntext = \"#e0ebf5\"\naccent = \"{accent}\"\ndanger = \"#e5484d\"\nmuted = \"#223344\"\nhighlight = \"#2a4055\"\nborder = \"#354d66\"\ndim_text = \"#8899aa\"\n"
    );
    fs::write(dir.join(format!("{id}.toml")), body).unwrap();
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
fn validation_hashless_hex_and_color_picker_confirm_and_cancel() {
    hosted(
        MODULE,
        "validation_hashless_hex_and_color_picker_confirm_and_cancel",
        run_validation_and_picker,
    );
}
fn run_validation_and_picker(mut host: Offscreen) {
    open_appearance(&mut host);
    click(&mut host, ADD_THEME_KEY);

    set_name(&mut host, "   ");
    click(&mut host, SAVE_KEY);
    assert!(
        te(&host).error == Some(EditorError::Name("Enter a theme name".into()))
            && !themes_directory().exists()
    );

    set_name(&mut host, "Hashless Theme");
    upd(&mut host, |a, _| {
        let p = &mut a.settings_dialog.theme_editor.pickers[ColorField::Accent.index()];
        p.edit_mut().replace_text("#not-a-color");
        p.edited();
    });
    click(&mut host, SAVE_KEY);
    assert_eq!(
        te(&host).error,
        Some(EditorError::Other(
            "Every color must be a valid CSS color".into()
        ))
    );

    let opening = te(&host).picker(ColorField::Accent).value();
    click(&mut host, "settings-theme-color-accent-button");
    set_color(&mut host, ColorField::Accent, Srgba::rgb(0xee, 0x22, 0x77));
    upd(&mut host, dismiss_settings_or_notice);
    assert!(
        !te(&host).popover_open()
            && te(&host).is_open()
            && te(&host).picker(ColorField::Accent).value() == opening
    );

    upd(&mut host, |a, _| {
        for (f, raw) in [
            (ColorField::Accent, "ff00aa"),
            (ColorField::Background, "rgba(17, 34, 51, 0.5)"),
            (ColorField::SyntaxKeyword, "11223380"),
        ] {
            let p = &mut a.settings_dialog.theme_editor.pickers[f.index()];
            p.edit_mut().replace_text(raw);
            p.edited();
            assert!(!p.invalid(), "{raw} must parse as a valid CSS color");
        }
    });
    click(&mut host, SAVE_KEY);
    wait(&mut host, |h| {
        shell::preferences(h.app()).theme == "hashless-theme"
    });
    let raw = fs::read_to_string(themes_directory().join("hashless-theme.toml")).unwrap();
    let parsed = parse_custom("hashless-theme", &raw).unwrap();
    assert_eq!(
        (
            parsed.colors.accent,
            parsed.colors.background,
            parsed.colors.syntax.keyword,
        ),
        (
            Rgba8::rgb(0xff, 0x00, 0xaa),
            Rgba8 {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0x80,
            },
            Some(Rgba8::rgb(0x11, 0x22, 0x33)),
        )
    );
}

#[test]
fn picking_and_saving_theme_preserves_system_mode_without_portal() {
    let path = format!("{MODULE}::picking_and_saving_theme_preserves_system_mode_without_portal");
    let empty_schemas = tempfile::tempdir().unwrap();
    let empty = empty_schemas.path().as_os_str();
    let env = [
        ("GSETTINGS_SCHEMA_DIR", empty),
        ("XDG_DATA_DIRS", empty),
        ("GSETTINGS_BACKEND", std::ffi::OsStr::new("memory")),
    ];
    in_own_process(&path, &env, run_system_mode_without_portal);
}
fn run_system_mode_without_portal() {
    let p = settings_path();
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, "mode = \"system\"\ntheme = \"azure-glow\"\n").unwrap();
    let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
    resize_window(&mut host, (1300.0, 760.0));
    shell::themes(host.app())
        .system_appearance()
        .apply_probe_result(None);
    wait(&mut host, |h| {
        !shell::themes(h.app()).system_available() && shell::preferences(h.app()).mode == "system"
    });

    open_appearance(&mut host);
    upd(&mut host, |a, _| {
        a.settings_dialog.theme_query.replace_text("Dracula");
    });
    click(&mut host, "settings-theme-card-dracula");
    let dracula_accent = shell::themes(host.app())
        .library()
        .resolve(Some("dracula"))
        .look()
        .kit
        .c
        .bg_accent;
    assert_eq!(
        (
            shell::preferences(host.app()).mode.as_str(),
            shell::preferences(host.app()).theme.as_str(),
            accent(&host),
        ),
        ("system", "dracula", dracula_accent)
    );

    upd(&mut host, |a, _| {
        a.settings_dialog.theme_query.replace_text("");
    });
    click(&mut host, ADD_THEME_KEY);
    set_name(&mut host, "Portal Free");
    set_color(&mut host, ColorField::Accent, Srgba::rgb(0x22, 0x99, 0xee));
    click(&mut host, SAVE_KEY);
    wait(&mut host, |h| {
        !te(h).is_open() && shell::preferences(h.app()).theme == "portal-free"
    });
    assert_eq!(
        (shell::preferences(host.app()).mode.as_str(), accent(&host),),
        ("system", Rgba8::rgb(0x22, 0x99, 0xee).color())
    );
}

#[test]
fn live_preview_symlinks_non_ascii_and_bundled_overrides() {
    let path = format!("{MODULE}::live_preview_symlinks_non_ascii_and_bundled_overrides");
    in_own_process(&path, &[], run_preview_symlinks_and_overrides);
}
fn run_preview_symlinks_and_overrides() {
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
    let source = fs::read_to_string(dir.join("my-theme.toml")).unwrap();
    let extras = r#"snow = true
tokens.layout = "floating"
tokens.header.card = { padding = 5 } # keep this
future = { enabled = true }

[tokens.tabs.card]
margin = [6, 8, 0, 8]
"#;
    fs::write(&target, format!("{source}{extras}")).unwrap();
    symlink(&target, &link).unwrap();

    two_windows(
        "mode = \"theme\"\ntheme = \"azure-glow\"\n",
        |mut first, mut second| {
            let (orig_acc, orig_str) = (
                accent(&first),
                first.app().look.syntax.color(Syntax::String),
            );
            open_appearance(&mut first);
            click(&mut first, ADD_THEME_KEY);
            let (p_acc, p_syn) = (Srgba::rgb(0x13, 0x57, 0x9b), Srgba::rgb(0x4a, 0x9e, 0xff));
            set_color(&mut first, ColorField::Accent, p_acc);
            set_color(&mut first, ColorField::SyntaxString, p_syn);
            let (w_acc, w_syn) = (
                Rgba8::rgb(0x13, 0x57, 0x9b).color(),
                Rgba8::rgb(0x4a, 0x9e, 0xff).color(),
            );
            assert_eq!(
                (
                    accent(&first),
                    first.app().look.syntax.color(Syntax::String)
                ),
                (w_acc, w_syn)
            );
            wait(&mut second, |h| {
                accent(h) == w_acc && h.app().look.syntax.color(Syntax::String) == w_syn
            });
            click(&mut first, CANCEL_KEY);
            assert_keyboard_stepped_aside(&first);
            assert!(
                !te(&first).is_open()
                    && accent(&first) == orig_acc
                    && first.app().look.syntax.color(Syntax::String) == orig_str
            );
            wait(&mut second, |h| accent(h) == orig_acc);

            for (label, want) in [("Ocean Blue", "ocean-blue-3"), ("日本語", "custom-theme")] {
                first.runtime().update(open_create);
                set_color(&mut first, ColorField::Accent, p_acc);
                set_color(&mut first, ColorField::SyntaxKeyword, p_syn);
                set_name(&mut first, label);
                first.runtime().update(save);
                wait(&mut first, |h| {
                    !te(h).is_open() && shell::preferences(h.app()).theme == want
                });
            }
            wait(&mut second, |h| {
                shell::preferences(h.app()).theme == "custom-theme" && accent(h) == w_acc
            });
            let saved = parse_custom(
                "ocean-blue-3",
                &fs::read_to_string(dir.join("ocean-blue-3.toml")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                saved.colors.syntax.keyword,
                Some(Rgba8::rgb(0x4a, 0x9e, 0xff))
            );
            assert_eq!(
                fs::read_to_string(dir.join("ocean-blue.toml")).unwrap(),
                "not valid toml"
            );
            assert_eq!(
                fs::read_link(dir.join("ocean-blue-2.toml")).unwrap(),
                dotfiles.join("missing.toml")
            );

            upd(&mut first, |a, tx| {
                shell::saved(a).change(|s| s.theme = "my-theme".into());
                shell::follow_look_tx(a, tx);
                open_edit(a, "my-theme", tx);
            });
            set_name(&mut first, "My Edited Theme");
            set_color(&mut first, ColorField::Accent, Srgba::rgb(0xaa, 0x33, 0xcc));
            first.runtime().update(save);
            let expected = Rgba8::rgb(0xaa, 0x33, 0xcc).color();
            for h in [&mut first, &mut second] {
                wait(h, |h| {
                    accent(h) == expected
                        && shell::themes(h.app())
                            .custom_theme("my-theme")
                            .is_some_and(|t| t.name == "My Edited Theme")
                });
            }
            upd(&mut first, |a, tx| {
                ask_delete(a, "my-theme".into(), "My Edited Theme".into(), tx)
            });
            click(&mut first, DELETE_CONFIRM_KEY);
            for h in [&mut first, &mut second] {
                wait(h, |h| {
                    shell::preferences(h.app()).theme == DEFAULT_ID
                        && shell::themes(h.app()).custom_theme("my-theme").is_none()
                });
            }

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

            first
                .runtime()
                .update(|a, tx| open_edit(a, "linked-theme", tx));
            set_name(&mut first, "Linked Updated");
            set_color(&mut first, ColorField::Accent, Srgba::rgb(0xaa, 0x33, 0xcc));
            assert!(first.app().look.snow && first.app().look.slots.header.card.floats());
            first.runtime().update(save);
            wait(&mut first, |h| {
                shell::themes(h.app())
                    .custom_theme("linked-theme")
                    .is_some_and(|t| {
                        t.name == "Linked Updated" && t.snow && t.look().slots.header.card.floats()
                    })
            });
            assert_eq!(fs::read_link(&link).unwrap(), target);
            let saved = fs::read_to_string(&target).unwrap();
            assert!(saved.contains("Linked Updated") && saved.contains(extras));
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
}

#[test]
fn multi_window_preview_ownership_mode_switches_and_omarchy_precedence() {
    let path =
        format!("{MODULE}::multi_window_preview_ownership_mode_switches_and_omarchy_precedence");
    in_own_process(&path, &[], run_preview_ownership);
}
fn run_preview_ownership() {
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

            set_color(&mut first, ColorField::Accent, Srgba::rgb(0x11, 0x66, 0xaa));
            set_color(
                &mut second,
                ColorField::Accent,
                Srgba::rgb(0xcc, 0x44, 0x22),
            );
            wait(&mut first, |h| {
                accent(h) == Rgba8::rgb(0xcc, 0x44, 0x22).color()
            });
            upd(&mut first, |a, _| close_settings(a));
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
                !shell::saved_previewing(h.app()) && accent(h) == latte
            });

            first.runtime().update(open_create);
            set_color(&mut first, ColorField::Accent, Srgba::rgb(0xde, 0x11, 0x99));
            wait(&mut second, |h| shell::saved_previewing(h.app()));
            click(&mut second, "settings-switch-omarchy");
            let om_acc = Rgba8::rgb(0x44, 0xdd, 0x88).color();
            wait(&mut first, |h| {
                !shell::saved_previewing(h.app()) && accent(h) == om_acc
            });

            first.runtime().update(|a: &mut App, tx| {
                shell::saved(a).change(|s| s.mode = "theme".into());
                shell::follow_look_tx(a, tx);
            });
            let base_acc = accent(&first);
            second.runtime().update(open_create);
            set_color(
                &mut second,
                ColorField::Accent,
                Srgba::rgb(0xaa, 0x55, 0x11),
            );
            wait(&mut first, |h| shell::saved_previewing(h.app()));
            drop(second);
            wait(&mut first, |h| {
                !shell::saved_previewing(h.app()) && accent(h) == base_acc
            });
            writer::settle();
        },
    );
}

#[test]
fn ime_composition_stale_save_and_delete_a11y_isolation() {
    let path = format!("{MODULE}::ime_composition_stale_save_and_delete_a11y_isolation");
    in_own_process(&path, &[], run_ime_and_a11y);
}
fn run_ime_and_a11y() {
    let p = settings_path();
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    let cfg = "mode = \"theme\"\ntheme = \"azure-glow\"\n[keymap.default]\nescape = [\"Escape\", \"<Control>bracketleft\"]\n";
    fs::write(&p, cfg).unwrap();
    let mut host = Offscreen::new(UiThread::claim().unwrap(), startup::load_settings());
    resize_window(&mut host, (1300.0, 760.0));
    open_appearance(&mut host);

    click(&mut host, ADD_THEME_KEY);
    let stale_gen = te(&host).save_generation;
    let initial_theme = shell::preferences(host.app()).theme.clone();

    upd(&mut host, |_, tx| tx.focus(NAME_KEY, true));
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

    host.runtime().update(open_create);
    set_name(&mut host, "Sunset Glow");
    write_theme("stale-theme", "Stale Theme", "#12aa88");
    upd(&mut host, move |a, tx| {
        finish_save(a, stale_gen, Ok("stale-theme".into()), tx);
        finish_save(a, stale_gen, Err(std::io::Error::other("stale")), tx);
    });
    assert!(
        te(&host).name.text == "Sunset Glow"
            && shell::preferences(host.app()).theme == initial_theme
            && te(&host).error.is_none()
    );

    host.runtime().update(save);
    wait(&mut host, |h| {
        shell::themes(h.app()).custom_theme("sunset-glow").is_some() && !te(h).is_open()
    });
    idle(&mut host);

    upd(&mut host, |a, _| {
        a.settings_dialog.theme_query.replace_text("Sunset Glow")
    });
    click(&mut host, "settings-theme-delete-sunset-glow");
    let tree = host.tree();
    assert!(
        view::all(&tree, &|n| n["key"]
            .as_str()
            .is_some_and(|k| k.starts_with("settings-nav-")))
        .is_empty()
    );
    click(&mut host, DELETE_CONFIRM_KEY);
    wait(&mut host, |h| {
        shell::themes(h.app()).custom_theme("sunset-glow").is_none()
    });
    assert!(!themes_directory().join("sunset-glow.toml").exists());
}

// SPDX-License-Identifier: MIT

use std::fs;
use std::path::Path;
use std::rc::Rc;

use strata_components::preview_drawer::{FindStatus, HostedPreview};
use strata_core::model::Location;
use strata_fs::services::PreviewContent;

use super::super::plugin::{
    PLUGIN_ERROR_KEY, PLUGIN_FALLBACK_BTN_KEY, PLUGIN_PANEL_KEY, PLUGIN_SETTINGS_BTN_KEY,
    PLUGIN_SIMPLE_KEY, PluginBody,
};
use super::*;
use crate::plugins::{PluginService, TestServiceGuard, install_test_service};

fn write_plugin(root: &Path, folder: &str, manifest: &str, script: &str) {
    let dir = root.join(folder);
    fs::create_dir_all(&dir).expect("create plugin dir");
    fs::write(dir.join("manifest.toml"), manifest).expect("write manifest");
    fs::write(dir.join("init.luau"), script).expect("write script");
}

fn mount_test_plugins(
    h: &mut Offscreen,
    setup: impl FnOnce(&Path),
    enable_watcher: bool,
) -> (tempfile::TempDir, Rc<PluginService>, TestServiceGuard) {
    let root = tempfile::tempdir().expect("temp plugin root");
    let user_dir = root.path().join("plugins");
    let cfg_path = root.path().join("plugins.toml");
    fs::create_dir_all(&user_dir).expect("mkdir user plugins");
    setup(&user_dir);
    let svc = PluginService::new_for_test(user_dir, Vec::new(), cfg_path, enable_watcher);
    let guard = install_test_service(Rc::clone(&svc));
    let svc_app = Rc::clone(&svc);
    upd(h, move |app, _| {
        app.plugins.swap_service_for_test(svc_app);
    });
    (root, svc, guard)
}

hosted_test!(
    pre_builtin_override_fallback_passthrough_post_builtin_and_global_disable,
    |h| {
        let (_root, _svc, _guard) = mount_test_plugins(
            &mut h,
            |user| {
                // High priority pre-builtin plugin that declines files starting with "pass"
                write_plugin(
                    user,
                    "pre.sniffer",
                    r#"
api_version = 1
id = "pre.sniffer"
name = "Pre Sniffer"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["txt"]
priority = 20
override_builtin = true
"#,
                    r#"
local M = {}
function M.preview(ctx)
    if string.sub(ctx.file.name, 1, 4) == "pass" then
        return nil
    end
    return ui.simple_preview({
        info = { { label = "HANDLER", value = "pre-override" } },
    })
end
return M
"#,
                );
                // Post-builtin plugin for unknown extension `.custom`
                write_plugin(
                    user,
                    "post.custom",
                    r#"
api_version = 1
id = "post.custom"
name = "Post Custom"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["custom"]
priority = 10
override_builtin = false
"#,
                    r#"
local M = {}
function M.preview(ctx)
    return ui.simple_preview({
        info = { { label = "HANDLER", value = "post-fallback" } },
    })
end
return M
"#,
                );
            },
            false,
        );

        let dir = listed_with(
            &mut h,
            &[
                ("override.txt", "plain text"),
                ("pass.txt", "should fall through"),
                ("item.custom", "\x00\x01\x02"),
            ],
        );
        disable_auto_preview(&mut h);
        let p = Recorded::default();
        install(&mut h, &p);

        // 1. Pre-builtin override intercepts BEFORE LocalPreviewProvider runs.
        select(&mut h, &Location::local(dir.path().join("override.txt")));
        focus_view(&mut h);
        space(&mut h);
        wait_until(&mut h, |h| {
            matches!(
                &h.app().preview.viewer,
                Viewer::Plugin(pv) if pv.plugin_id == "pre.sniffer"
            )
        });
        assert_eq!(
            p.count(),
            0,
            "built-in provider must not run on pre-builtin match"
        );

        // 2. Pre-builtin returning nil (Fallback) falls through cleanly to LocalPreviewProvider.
        select(&mut h, &Location::local(dir.path().join("pass.txt")));
        p.wait_for(&mut h, 0);
        p.answer_as(
            0,
            "text/plain",
            PreviewContent::Text {
                content: "builtin-body".to_owned(),
                truncated: false,
            },
        );
        wait_for_code_preview(&mut h);

        // 3. Post-builtin plugin runs when LocalPreviewProvider yields Unsupported.
        select(&mut h, &Location::local(dir.path().join("item.custom")));
        p.wait_for(&mut h, 1);
        p.answer(1, PreviewContent::Unsupported);
        wait_until(&mut h, |h| {
            matches!(
                &h.app().preview.viewer,
                Viewer::Plugin(pv) if pv.plugin_id == "post.custom"
            )
        });

        // 4. Disabling plugins_enabled globally skips all plugins cleanly.
        set_prefs(&mut h, |prefs| prefs.plugins_enabled = false);
        upd(&mut h, |app, tx| {
            shell::sync_live_preferences(app, tx);
        });
        p.wait_for(&mut h, 2);
        p.answer(2, PreviewContent::Unsupported);
        wait_until(&mut h, |h| {
            matches!(h.app().preview.viewer, Viewer::Message { .. })
        });
    }
);

hosted_test!(
    simple_preview_renders_header_copies_values_and_dispatches_actions,
    |h| {
        let (_root, _svc, _guard) = mount_test_plugins(
            &mut h,
            |user| {
                write_plugin(
                    user,
                    "acme.simple",
                    r#"
api_version = 1
id = "acme.simple"
name = "Simple Asset"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["clipboard"]
[preview]
extensions = ["asset"]
override_builtin = true
"#,
                    r#"
local M = {}
function M.preview(ctx)
    return ui.simple_preview({
        header_details = { "512 x 512", "Asset v2" },
        badges = { { label = "Verified", tone = "success" } },
        info = {
            { label = "CHECKSUM", value = "deadbeef", monospace = true, copyable = true },
        },
        actions = {
            { label = "Copy summary", handler = "copy_summary", payload = { tag = "ok" } },
        },
    })
end
function M.on_action(state, action_id, payload)
    if action_id == "copy_summary" then
        strata.clipboard.copy("summary:" .. tostring(payload.tag))
    end
end
return M
"#,
                );
            },
            false,
        );

        let dir = listed_with(&mut h, &[("hero.asset", "data")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("hero.asset")));
        focus_view(&mut h);
        space(&mut h);

        wait_until(&mut h, |h| has_element_key(h, PLUGIN_SIMPLE_KEY));
        assert_eq!(
            h.app().preview.header.details,
            vec!["512 x 512".to_owned(), "Asset v2".to_owned()]
        );

        // Press the copyable info row button -> clipboard receives "deadbeef".
        let copy_key = format!("{PLUGIN_SIMPLE_KEY}-info-0-copy");
        assert!(has_element_key(&h, &copy_key));
        focus_key(&mut h, &copy_key);
        key(&mut h, Key::Enter);
        assert_eq!(crate::clipboard::fallback_text(h.app()), Some("deadbeef"));

        // Press the quick action button -> Luau on_action copies "summary:ok".
        let action_key = format!("{PLUGIN_SIMPLE_KEY}-action-0");
        assert!(has_element_key(&h, &action_key));
        focus_key(&mut h, &action_key);
        key(&mut h, Key::Enter);
        wait_until(&mut h, |h| {
            crate::clipboard::fallback_text(h.app()) == Some("summary:ok")
        });
    }
);

hosted_test!(
    interactive_panel_dispatches_actions_find_and_protects_left_key_in_text_field,
    |h| {
        let (_root, _svc, _guard) = mount_test_plugins(
            &mut h,
            |user| {
                write_plugin(
                    user,
                    "acme.panel",
                    r#"
api_version = 1
id = "acme.panel"
name = "Interactive Panel"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["panel"]
override_builtin = true
"#,
                    r#"
local M = {}
function M.open(ctx)
    return { count = 0, query = "", match_idx = 1, text = "abc" }
end
function M.render(state, panel_ctx)
    return {
        searchable = true,
        node = ui.col({}, {
            ui.text("Count: " .. tostring(state.count), { key = "count-label" }),
            ui.button({ key = "inc-btn", label = "Increment", on_press = "inc" }),
            ui.segmented({
                key = "mode-seg",
                value = "one",
                options = {
                    { value = "one", label = "One" },
                    { value = "two", label = "Two" },
                },
                on_change = "mode",
            }),
            ui.info_row({ key = "hash-row", label = "Hash", value = "cafe", copyable = true }),
            ui.text_field({ key = "note-field", value = state.text, on_change = "edit" }),
        }),
    }
end
function M.on_action(state, action_id, payload)
    if action_id == "inc" then
        state.count += 1
    elseif action_id == "edit" and payload and payload.text then
        state.text = payload.text
    end
end
function M.on_find(state, query)
    state.query = query
    if query == "" then
        return nil
    end
    state.match_idx = 1
    return { current = 1, total = 3 }
end
function M.on_find_step(state, forward)
    if forward then
        state.match_idx = (state.match_idx % 3) + 1
    else
        state.match_idx = ((state.match_idx + 1) % 3) + 1
    end
    return { current = state.match_idx, total = 3 }
end
function M.on_find_end(state)
    state.query = ""
end
return M
"#,
                );
            },
            false,
        );

        let dir = listed_with(&mut h, &[("demo.panel", "bytes")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("demo.panel")));
        focus_view(&mut h);
        space(&mut h);

        wait_until(&mut h, |h| has_element_key(h, PLUGIN_PANEL_KEY));
        assert!(h.app().preview.viewer.searchable());

        // Trigger on_action via panel button press.
        focus_key(&mut h, "inc-btn");
        key(&mut h, Key::Enter);
        wait_until(&mut h, |h| tree_has_name(&h.tree(), "Count: 1"));

        // HostedPreview find -> find_step -> find_end roundtrip.
        upd(&mut h, |app, _| app.preview.viewer.find("needle"));
        wait_until(&mut h, |h| {
            h.app().preview.viewer.find_status()
                == Some(FindStatus {
                    current: Some(1),
                    total: 3,
                })
        });
        upd(&mut h, |app, _| app.preview.viewer.find_step(true));
        wait_until(&mut h, |h| {
            h.app().preview.viewer.find_status()
                == Some(FindStatus {
                    current: Some(2),
                    total: 3,
                })
        });
        upd(&mut h, |app, _| app.preview.viewer.find_end());
        assert_eq!(h.app().preview.viewer.find_status(), None);

        // Focus panel TextField -> leaves_on_left() is false and Left stays inside the text field!
        focus_key(&mut h, "note-field-input");
        wait_until(&mut h, |h| !h.app().preview.viewer.leaves_on_left());
        key(&mut h, Key::Left);
        assert_eq!(focused_key(&h).as_deref(), Some("note-field-input"));

        // Focusing a non-text control lets Left return to the file view.
        focus_key(&mut h, "inc-btn");
        wait_until(&mut h, |h| h.app().preview.viewer.leaves_on_left());
        key(&mut h, Key::Left);
        assert_eq!(focused_key(&h).as_deref(), Some("columns"));

        // Focusing suffixed non-text controls (-seg-0, -copy) also owns focus and returns Left.
        focus_key(&mut h, "mode-seg-seg-0");
        wait_until(&mut h, |h| h.app().preview.viewer.leaves_on_left());
        key(&mut h, Key::Left);
        assert_eq!(focused_key(&h).as_deref(), Some("columns"));

        focus_key(&mut h, "hash-row-copy");
        wait_until(&mut h, |h| h.app().preview.viewer.leaves_on_left());
        key(&mut h, Key::Left);
        assert_eq!(focused_key(&h).as_deref(), Some("columns"));
    }
);

hosted_test!(
    rapid_selection_cancels_inflight_plugin_and_drops_stale_reply,
    |h| {
        let (_root, _svc, _guard) = mount_test_plugins(
            &mut h,
            |user| {
                write_plugin(
                    user,
                    "acme.slow",
                    r#"
api_version = 1
id = "acme.slow"
name = "Slow Plugin"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["slow"]
override_builtin = true
"#,
                    r#"
local M = {}
function M.preview(ctx)
    if ctx.file.name == "first.slow" then
        -- Busy-loop long enough for selection switch to cancel or supersede it.
        local acc = 0
        for i = 1, 20000000 do
            acc = (acc + i) % 997
        end
    end
    return ui.simple_preview({
        info = { { label = "FILE", value = ctx.file.name } },
    })
end
return M
"#,
                );
            },
            false,
        );

        let dir = listed_with(&mut h, &[("first.slow", "1"), ("second.slow", "2")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("first.slow")));
        focus_view(&mut h);
        space(&mut h);

        // Immediately switch to second.slow before first.slow finishes.
        select(&mut h, &Location::local(dir.path().join("second.slow")));
        wait_until(&mut h, |h| {
            matches!(
                &h.app().preview.viewer,
                Viewer::Plugin(pv)
                    if matches!(
                        &pv.body,
                        PluginBody::Simple { preview, .. }
                            if preview.info.first().is_some_and(|row| row.value == "second.slow")
                    )
            )
        });
    }
);

hosted_test!(
    plugin_runtime_error_is_isolated_and_offers_builtin_fallback,
    |h| {
        let (_root, _svc, _guard) = mount_test_plugins(
            &mut h,
            |user| {
                write_plugin(
                    user,
                    "acme.broken",
                    r#"
api_version = 1
id = "acme.broken"
name = "Broken Preview"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["txt"]
override_builtin = true
"#,
                    r#"
local M = {}
function M.preview(ctx)
    error("kaboom from plugin")
end
return M
"#,
                );
            },
            false,
        );

        let dir = listed_with(&mut h, &[("notes.txt", "safe builtin content")]);
        disable_auto_preview(&mut h);
        let p = Recorded::default();
        install(&mut h, &p);

        select(&mut h, &Location::local(dir.path().join("notes.txt")));
        focus_view(&mut h);
        space(&mut h);

        wait_until(&mut h, |h| has_element_key(h, PLUGIN_ERROR_KEY));
        assert!(has_element_key(&h, PLUGIN_FALLBACK_BTN_KEY));
        assert!(has_element_key(&h, PLUGIN_SETTINGS_BTN_KEY));
        assert!(tree_has_name(&h.tree(), "Plugin error"));

        // Clicking "Show built-in preview" bypasses the broken plugin cleanly.
        focus_key(&mut h, PLUGIN_FALLBACK_BTN_KEY);
        key(&mut h, Key::Enter);
        p.wait_for(&mut h, 0);
        p.answer_as(
            0,
            "text/plain",
            PreviewContent::Text {
                content: "safe builtin content".to_owned(),
                truncated: false,
            },
        );
        wait_for_code_preview(&mut h);
    }
);

hosted_test!(live_config_and_auto_reload_refresh_open_preview, |h| {
    let (root, svc, _guard) = mount_test_plugins(
        &mut h,
        |user| {
            write_plugin(
                user,
                "acme.reloadable",
                r#"
api_version = 1
id = "acme.reloadable"
name = "Reloadable"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["rel"]
override_builtin = true
[defaults]
greeting = "hello"
"#,
                r#"
local M = {}
function M.open(ctx)
    return { greeting = ctx.config.greeting }
end
function M.on_config_change(state, cfg)
    state.greeting = cfg.greeting
end
function M.render(state, panel_ctx)
    return ui.text("v1:" .. tostring(state.greeting))
end
return M
"#,
            );
        },
        true,
    );

    let dir = listed_with(&mut h, &[("test.rel", "x")]);
    disable_auto_preview(&mut h);
    select(&mut h, &Location::local(dir.path().join("test.rel")));
    focus_view(&mut h);
    space(&mut h);

    wait_until(&mut h, |h| tree_has_name(&h.tree(), "v1:hello"));

    // Live setting change updates open panel without closing it.
    svc.set_setting(
        "acme.reloadable",
        "greeting".to_owned(),
        serde_json::json!("bonjour"),
    );
    wait_until(&mut h, |h| tree_has_name(&h.tree(), "v1:bonjour"));

    // Editing init.luau on disk auto-reloads and refreshes the open preview live.
    let script_v2 = r#"
local M = {}
function M.preview(ctx)
    return ui.simple_preview({
        info = { { label = "GREETING", value = "v2:" .. tostring(ctx.config.greeting) } },
    })
end
return M
"#;
    fs::write(
        root.path().join("plugins/acme.reloadable/init.luau"),
        script_v2,
    )
    .expect("rewrite plugin");
    assert!(h.run_until(PATIENCE, |h| {
        svc.poll_watcher_now();
        tree_has_name(&h.tree(), "v2:bonjour")
    }));
});

hosted_test!(zero_ms_timer_in_open_delivers_update_without_race, |h| {
    let (_root, _svc, _guard) = mount_test_plugins(
        &mut h,
        |user| {
            write_plugin(
                user,
                "acme.instant",
                r#"
api_version = 1
id = "acme.instant"
name = "Instant Timer"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
capabilities = ["timer"]
[preview]
extensions = ["inst"]
override_builtin = true
"#,
                r#"
local M = {}
function M.open(ctx)
    strata.timer.after_ms(0, "instant")
    return { ticks = 0 }
end
function M.render(state, panel_ctx)
    return ui.text("tick:" .. tostring(state.ticks))
end
function M.on_action(state, action_id, payload)
    if action_id == "instant" then
        state.ticks += 1
    end
end
return M
"#,
            );
        },
        false,
    );

    let dir = listed_with(&mut h, &[("fast.inst", "x")]);
    disable_auto_preview(&mut h);
    select(&mut h, &Location::local(dir.path().join("fast.inst")));
    focus_view(&mut h);
    space(&mut h);

    wait_until(&mut h, |h| tree_has_name(&h.tree(), "tick:1"));
});

hosted_test!(plugin_change_ignored_when_plugins_globally_disabled, |h| {
    let (_root, svc, _guard) = mount_test_plugins(
        &mut h,
        |user| {
            write_plugin(
                user,
                "acme.txt",
                r#"
api_version = 1
id = "acme.txt"
name = "Txt Plugin"
version = "1.0.0"
entry = "init.luau"
kinds = ["preview"]
[preview]
extensions = ["txt"]
override_builtin = true
"#,
                r#"
local M = {}
function M.preview(ctx)
    return ui.simple_preview({ info = { { label = "K", value = "V" } } })
end
return M
"#,
            );
        },
        false,
    );

    let dir = listed_with(&mut h, &[("note.txt", "hello")]);
    disable_auto_preview(&mut h);
    set_prefs(&mut h, |prefs| prefs.plugins_enabled = false);
    upd(&mut h, |app, tx| {
        shell::sync_live_preferences(app, tx);
    });
    let p = Recorded::default();
    install(&mut h, &p);

    select(&mut h, &Location::local(dir.path().join("note.txt")));
    focus_view(&mut h);
    space(&mut h);
    p.wait_for(&mut h, 0);
    p.answer_as(
        0,
        "text/plain",
        PreviewContent::Text {
            content: "hello".to_owned(),
            truncated: false,
        },
    );
    wait_for_code_preview(&mut h);

    // Reloading plugins while globally disabled must NOT trigger a reload of the open builtin view.
    let before = p.count();
    let rev_before = svc.revision();
    svc.reload_plugin("acme.txt");
    svc.reload_all();
    wait_until(&mut h, |_| svc.revision() >= rev_before + 2);
    assert_eq!(p.count(), before);
});

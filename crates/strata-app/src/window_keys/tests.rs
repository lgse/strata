// SPDX-License-Identifier: MIT

use rune::{Key, Mods, Tx};
use strata_core::model::Location;

use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, fixture, hosted_after,
        view::{idle, press},
    },
};

fn focus_view(host: &mut Offscreen) {
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(app).unwrap().to_owned(), true)
    });
    idle(host);
}

fn selected(host: &Offscreen) -> Vec<String> {
    host.app()
        .browser()
        .selected_entries()
        .into_iter()
        .map(|e| e.display_name)
        .collect()
}

#[test]
fn escape_selection_hidden_column_and_structural_aliases() {
    hosted_after(
        "window_keys::tests",
        "escape_selection_hidden_column_and_structural_aliases",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(
                file,
                "single_click_previews = false\ntype_to_search = false\n[keymap.default]\nactivate = [\"Return\", \"o\"]\nescape = [\"Escape\", \"<Control>bracketleft\"]\n",
            )
            .unwrap();
        },
        test_window_keys,
    );
}

fn test_window_keys(mut host: Offscreen) {
    let plain = Mods::default();
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..plain
    };
    let folder = fixture();
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().column_entry_counts(0).is_some()
    }));
    idle(&mut host);

    // Escape outside files clears selection without stealing focus.
    focus_view(&mut host);
    press(&mut host, Key::End, plain);
    assert_eq!(selected(&host), ["todo.txt"]);
    host.runtime()
        .update(|_: &mut App, tx| tx.focus("header-appearance", true));
    idle(&mut host);
    press(&mut host, Key::Escape, plain);
    let focused = host
        .runtime()
        .elements()
        .into_iter()
        .find(|e| e.focused)
        .and_then(|e| e.key);
    assert!(selected(&host).is_empty() && focused.as_deref() == Some("header-appearance"));

    // Escape in Icons closes hidden deeper column on second press.
    focus_view(&mut host);
    press(&mut host, Key::Home, plain);
    assert!(host.run_until(PATIENCE, |h| h.app().browser().location_at(1).is_some()));
    host.runtime().update(|app, tx| {
        shell::show_view(app, "icons", tx);
    });
    idle(&mut host);
    focus_view(&mut host);
    press(&mut host, Key::Escape, plain);
    assert!(selected(&host).is_empty() && host.app().browser().location_at(1).is_some());
    press(&mut host, Key::Escape, plain);
    assert!(host.app().browser().location_at(1).is_none());

    // Structural aliases in List: 'o' activates folder, Ctrl+[ cancels inline rename.
    host.runtime().update(|app, tx| {
        shell::show_view(app, "list", tx);
    });
    idle(&mut host);
    focus_view(&mut host);
    press(&mut host, Key::Home, plain);
    press(&mut host, Key::Down, plain);
    assert_eq!(selected(&host), ["documents"]);
    press(&mut host, Key::Text("o".into()), plain);
    let docs = Location::local(folder.path().join("documents"));
    assert!(host.run_until(PATIENCE, |h| {
        h.app().browser().location_at(0) == Some(docs.clone())
            && h.app()
                .browser()
                .column_entry_counts(0)
                .is_some_and(|c| c.total > 0)
    }));
    press(&mut host, Key::Home, plain);
    press(&mut host, Key::Function(2), plain);
    assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
    press(&mut host, Key::Command('['), ctrl);
    assert!(
        !host.app().rename.state.is_open() && folder.path().join("documents/notes.txt").exists()
    );
}

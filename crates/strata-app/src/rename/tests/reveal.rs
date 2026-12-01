// SPDX-License-Identifier: MIT

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::model::Location;

use super::{press, replace_field};
use crate::{
    host::offscreen::Offscreen,
    shell,
    test_support::{PATIENCE, folder_of, hosted},
};

const MODULE: &str = "rename::tests::reveal";

fn shown_whole(host: &mut Offscreen, name: &str) -> bool {
    fn find_key(node: &Value, name: &str) -> Option<String> {
        if (node["role"] == "list-box-option" || node["role"] == "list-item")
            && node["name"] == name
        {
            return node["key"].as_str().map(str::to_owned);
        }
        node["children"]
            .as_array()?
            .iter()
            .find_map(|c| find_key(c, name))
    }
    let Some(key) = find_key(&host.tree(), name) else {
        return false;
    };
    host.runtime().elements().into_iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some(key.as_str())
            && el.visible == el.rect
            && el.rect[3] > 0.0
    })
}

#[test]
fn renamed_to_the_top_is_revealed_in_columns_and_list() {
    hosted(
        MODULE,
        "renamed_to_the_top_is_revealed_in_columns_and_list",
        |mut host| {
            for mode in ["columns", "list"] {
                let names: Vec<String> = (0..80).map(|i| format!("m-entry-{i:03}")).collect();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                let folder = folder_of(&refs);
                host.runtime().update(move |app, tx| {
                    let _ = shell::show_view(app, mode, tx);
                });
                while host.turn() {}
                host.app().open(Location::local(folder.path()));
                assert!(host.run_until(PATIENCE, |h| {
                    h.app().browser().location_at(0) == Some(Location::local(folder.path()))
                        && h.app().browser().column_entry_counts(0).is_some()
                }));
                while host.turn() {}

                press(&mut host, Key::Down, Mods::default());
                press(&mut host, Key::End, Mods::default());
                assert!(host.run_until(PATIENCE, |h| {
                    h.app()
                        .browser()
                        .focused_entry()
                        .is_some_and(|e| e.display_name == "m-entry-079")
                }));
                assert!(!shown_whole(&mut host, "m-entry-000"));

                press(&mut host, Key::Function(2), Mods::default());
                assert!(host.run_until(PATIENCE, |h| h.app().rename.state.is_open()));
                replace_field(&mut host, "a");
                press(&mut host, Key::Enter, Mods::default());
                assert!(host.run_until(PATIENCE, |_| folder.path().join("a").exists()));

                let mut whole = false;
                for _ in 0..200 {
                    if shown_whole(&mut host, "a") {
                        whole = true;
                        break;
                    }
                    host.wait(std::time::Duration::from_millis(25));
                    host.turn();
                }
                assert!(whole, "renamed row not shown whole in {mode}");
            }
        },
    );
}

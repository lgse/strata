// SPDX-License-Identifier: MIT

use super::*;
use crate::settings::{Preferences, load, parse_preferences, settings_path};

fn section(id: u32, name: &str, pins: &[&str]) -> SidebarSection {
    SidebarSection {
        id,
        name: name.to_owned(),
        collapsed: false,
        pins: pins.iter().map(|pin| (*pin).to_owned()).collect(),
    }
}

fn uris(list: &[&str]) -> Vec<String> {
    list.iter().map(|uri| (*uri).to_owned()).collect()
}

#[test]
fn names_are_trimmed_bounded_and_unique_without_case() {
    let sections = vec![section(1, "Work", &[]), section(2, "Music", &[])];
    let long = "x".repeat(NAME_LIMIT + 1);
    for (name, renamed, expected) in [
        ("  ", None, Some(NameProblem::Empty)),
        (long.as_str(), None, Some(NameProblem::TooLong)),
        ("a\tb", None, Some(NameProblem::ControlCharacter)),
        (" work ", None, Some(NameProblem::Taken)),
        ("WORK", Some(1), None),
        ("music", Some(1), Some(NameProblem::Taken)),
        ("Travel", None, None),
    ] {
        assert_eq!(name_problem(&sections, name, renamed), expected, "{name:?}");
    }
}

#[test]
fn sections_are_added_renamed_moved_and_removed() {
    let mut sections = Vec::new();
    assert_eq!(add(&mut sections, " Work "), Some(1));
    assert_eq!(add(&mut sections, "work"), None);
    assert_eq!(add(&mut sections, "Travel"), Some(2));
    assert!(remove(&mut sections, 1));
    assert_eq!(
        add(&mut sections, "Music"),
        Some(3),
        "a removed section's id is not handed to the next one while a later id is in use"
    );
    assert_eq!(sections[0].name, "Travel");

    assert!(!rename(&mut sections, 2, "music"));
    assert!(!rename(&mut sections, 2, "Travel"));
    assert!(rename(&mut sections, 2, "Trips"));
    assert_eq!(sections[0].name, "Trips");

    assert!(!can_shift(&sections, 2, Shift::Up) && can_shift(&sections, 2, Shift::Down));
    assert!(!shift(&mut sections, 2, Shift::Up));
    assert!(shift(&mut sections, 2, Shift::Down));
    assert_eq!(
        sections.iter().map(|s| s.id).collect::<Vec<_>>(),
        [3, 2],
        "moving down trades places with the next section"
    );
    assert!(!shift(&mut sections, 2, Shift::Down) && !shift(&mut sections, 9, Shift::Up));
    assert!(!remove(&mut sections, 9));
}

#[test]
fn a_pin_is_listed_under_one_section_at_a_time() {
    let mut sections = vec![section(1, "Work", &["file:///a"]), section(2, "Music", &[])];
    assert_eq!(section_of(&sections, "file:///a"), Some(1));

    assert!(assign(
        &mut sections,
        &uris(&["file:///a", "file:///b"]),
        Some(2)
    ));
    assert_eq!(
        (sections[0].pins.len(), sections[1].pins.clone()),
        (0, uris(&["file:///a", "file:///b"]))
    );
    assert!(
        !assign(&mut sections, &uris(&["file:///a"]), Some(2)),
        "a pin already under the section changes nothing"
    );
    assert!(
        !assign(&mut sections, &uris(&["file:///a"]), Some(9))
            && section_of(&sections, "file:///a") == Some(2),
        "an unknown section takes no pin from the others"
    );
    assert!(assign(&mut sections, &uris(&["file:///a"]), None));
    assert_eq!(section_of(&sections, "file:///a"), None);
    assert_eq!(section_of(&sections, "file:///b"), Some(2));

    assert!(set_collapsed(&mut sections, 2, true) && sections[1].collapsed);
    assert!(!set_collapsed(&mut sections, 2, true) && !set_collapsed(&mut sections, 9, true));
}

#[test]
fn a_hand_edited_list_keeps_one_section_per_id_and_one_home_per_pin() {
    let saved = vec![
        section(1, " Work ", &["file:///a", "file:///a", "file:///b"]),
        section(1, "Twin", &["file:///c"]),
        section(2, "   ", &["file:///d"]),
        section(3, "Music", &["file:///b", "file:///e"]),
    ];
    assert_eq!(
        listed(&saved),
        [
            section(1, "Work", &["file:///a", "file:///b"]),
            section(3, "Music", &["file:///e"]),
        ]
    );
}

#[test]
fn a_hand_edited_file_loads_tidied_and_owes_the_repair_a_save() {
    crate::test_support::in_own_process(
        "settings::sidebar_sections::tests::a_hand_edited_file_loads_tidied_and_owes_the_repair_a_save",
        || {
            let path = settings_path();
            std::fs::create_dir_all(path.parent().expect("a parent")).expect("the folder");
            // The twin's fold and name would otherwise pass for the listed section's.
            let hand_edited = "[[sidebar_sections]]\nid = 1\nname = \"Work\"\npins = [\"file:///a\"]\n\
                               [[sidebar_sections]]\nid = 1\nname = \"Twin\"\ncollapsed = true\n";
            std::fs::write(&path, hand_edited).expect("the file");

            let (loaded, saving) = load();
            assert_eq!(
                loaded.sidebar_sections,
                [section(1, "Work", &["file:///a"])]
            );
            assert_eq!(name_problem(&loaded.sidebar_sections, "Twin", None), None);
            assert!(saving.setting_unsaved("sidebar_sections"));
        },
    );
}

#[test]
fn saved_sections_round_trip_and_salvage_valid_entries() {
    let saved = Preferences {
        pin_aliases: [("sftp://host/srv".into(), "Production".into())].into(),
        sidebar_sections: vec![
            SidebarSection {
                collapsed: true,
                ..section(4, "Work", &["file:///home/me/work", "sftp://host/srv"])
            },
            section(7, "Empty", &[]),
        ],
        ..Preferences::default()
    };
    let text = toml::to_string(&saved).expect("serializes");
    let loaded = parse_preferences(&text).expect("parses");
    assert_eq!(loaded.sidebar_sections, saved.sidebar_sections);
    assert_eq!(loaded.pin_aliases, saved.pin_aliases);
    assert!(
        !toml::to_string(&Preferences::default())
            .expect("serializes")
            .contains("sidebar_sections"),
        "no sections, no key"
    );

    let salvaged = parse_preferences(
        "show_hidden = \"yes\"\n\
         [[sidebar_sections]]\nid = 1\nname = \"Work\"\npins = [\"file:///a\", 5]\n\
         [[sidebar_sections]]\nid = \"two\"\nname = \"Broken\"\n",
    )
    .expect("salvages");
    assert_eq!(
        salvaged.sidebar_sections,
        [
            section(1, "Work", &["file:///a"]),
            section(0, "Broken", &[])
        ],
        "an entry keeps every field that still reads"
    );
}

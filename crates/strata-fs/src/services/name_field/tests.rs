// SPDX-License-Identifier: MIT

use super::{Naming, name_field_error, rename_stem_end};

const BLANK: Option<&str> = Some("Enter a name");
const SLASH: Option<&str> = Some("Names cannot contain /");
const RESERVED: Option<&str> = Some("That name is reserved");
const FOLDER: Option<&str> = Some("An existing file can’t become a folder");

#[test]
fn rename_stem_selection_and_field_validation_rules() {
    for (name, end) in [
        ("report.txt", 6),
        ("archive.tar.gz", 11),
        ("README", 6),
        (".gitignore", 10),
        (".config.toml", 7),
        ("trailing.", 8),
        ("", 0),
        ("résumé.pdf", 6),
        ("日本語.txt", 3),
        ("māo", 3),
    ] {
        assert_eq!(rename_stem_end(name), end, "{name:?}");
    }

    for naming in [Naming::Single, Naming::Path, Naming::NewItem] {
        for is_dir in [false, true] {
            assert_eq!(name_field_error("", naming, is_dir), None);
        }
    }

    for (name, naming, is_dir, expected) in [
        ("notes.txt", Naming::Single, false, None),
        ("docs/notes.txt", Naming::Single, false, SLASH),
        ("..", Naming::Single, false, RESERVED),
        ("   ", Naming::Single, false, BLANK),
        ("docs/notes.txt", Naming::Path, false, None),
        ("../notes.txt", Naming::Path, false, None),
        ("bad//name", Naming::Path, false, BLANK),
        ("docs/..", Naming::Path, false, RESERVED),
        ("docs/", Naming::Path, true, None),
        ("docs/", Naming::Path, false, FOLDER),
        ("docs/", Naming::NewItem, false, None),
        ("a//b/", Naming::NewItem, false, BLANK),
    ] {
        assert_eq!(
            name_field_error(name, naming, is_dir),
            expected,
            "{name:?} {naming:?}"
        );
    }
}

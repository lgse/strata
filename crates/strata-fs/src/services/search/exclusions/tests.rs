// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn exclusions_match_folder_names_expanded_paths_and_normalize_rules() {
    let check = |ex: &SearchExclusions, path: &Path, dir: bool| {
        let base = path.file_name().expect("base").to_str().expect("utf8");
        ex.is_excluded(path, base, dir)
    };

    let by_name = SearchExclusions::from_strings(&["cache".into()]);
    for (p, dir, expected) in [
        ("/project/cache", true, true),
        ("/other/CACHE", true, true),
        ("/project/cache/nested/file.py", false, true),
        ("/project/cache", false, false),
        ("/project/caches", true, false),
    ] {
        assert_eq!(check(&by_name, Path::new(p), dir), expected, "{p}");
    }

    let home = glib::home_dir();
    let by_dir = SearchExclusions::from_strings(&["~/Secret/./nested//".into()]);
    for (suffix, expected) in [
        ("Secret/nested", true),
        ("Secret/nested/file.txt", true),
        ("Secret/nested-other/file.txt", false),
        ("Other/Secret/nested", false),
        ("secret/nested/file.txt", false),
    ] {
        assert_eq!(
            check(&by_dir, &home.join(suffix), true),
            expected,
            "{suffix}"
        );
    }

    let normalized = SearchExclusions::from_strings(&[
        " Cache/ ".into(),
        "cache".into(),
        "~/Secret//./nested".into(),
        home.join("Secret/nested").to_string_lossy().into_owned(),
        "relative/sub".into(),
        "~someone".into(),
        "/".into(),
        "~".into(),
        "/var/../".into(),
        ".".into(),
        "..".into(),
        "bad\0name".into(),
        home.to_string_lossy().into_owned(),
    ]);
    assert_eq!(
        normalized,
        SearchExclusions::from_strings(&["cache".into(), "~/Secret/nested".into()])
    );
    assert!(!normalized.is_excluded(Path::new("/var/other"), "other", true));
}

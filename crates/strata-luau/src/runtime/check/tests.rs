// SPDX-License-Identifier: MIT

use std::{fs, path::Path};

use super::{check_plugin_dir, check_plugin_load};

const MANIFEST: &str = r#"id = "you.example"
name = "Example"
version = "1.0.0"
api_version = 1
kinds = ["preview"]

[preview]
extensions = ["example"]
"#;

/// A file in a test plugin: its path in the directory and its text.
type File<'a> = (&'a str, &'a str);

fn plugin(files: &[File]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary directory");
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
        fs::write(path, text).expect("write file");
    }
    dir
}

#[test]
fn every_bundled_plugin_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/plugins");
    let mut checked = 0;
    for entry in fs::read_dir(&root).expect("bundled plugins") {
        let dir = entry.expect("entry").path();
        assert_eq!(
            check_plugin_load(&dir),
            Vec::<String>::new(),
            "{}",
            dir.display()
        );
        checked += 1;
    }
    assert!(checked > 0);
}

#[test]
fn reports_each_kind_of_problem() {
    let cases: &[(&str, &[File], &str)] = &[
        (
            "no manifest",
            &[("init.luau", "return {}")],
            "manifest.toml is missing",
        ),
        (
            "invalid manifest",
            &[
                ("manifest.toml", "id = \"you.example\"\n"),
                ("init.luau", "return {}"),
            ],
            "missing field",
        ),
        (
            "missing entry",
            &[("manifest.toml", MANIFEST)],
            "failed to resolve entry",
        ),
        (
            "syntax error in a module",
            &[
                ("manifest.toml", MANIFEST),
                ("init.luau", "return {}"),
                ("lib/parser.luau", "local x =\nreturn x"),
            ],
            "lib/parser.luau:",
        ),
    ];
    for (name, files, expected) in cases {
        let dir = plugin(files);
        let problems = check_plugin_dir(dir.path());
        assert!(
            problems.iter().any(|problem| problem.contains(expected)),
            "{name}: expected {expected:?} in {problems:?}"
        );
        assert!(
            problems.iter().all(|problem| problem == problem.trim_end()),
            "{name}: trailing whitespace in {problems:?}"
        );
    }
}

#[test]
fn entry_is_compiled_once_whatever_its_name() {
    for entry in ["init.luau", "main.lua", ".src/main.luau"] {
        let manifest = format!("entry = \"{entry}\"\n{MANIFEST}");
        let dir = plugin(&[("manifest.toml", &manifest), (entry, "local x =")]);
        let problems = check_plugin_dir(dir.path());
        assert_eq!(problems.len(), 1, "{entry}: {problems:?}");
        assert!(
            problems[0].contains(&format!("{entry}:1:")),
            "{entry}: {problems:?}"
        );
    }
}

#[test]
fn definition_files_and_hidden_directories_are_not_compiled() {
    let dir = plugin(&[
        ("manifest.toml", MANIFEST),
        ("init.luau", "return {}"),
        ("types/strata.d.luau", "declare strata: any"),
        (".cache/draft.luau", "local x ="),
    ]);
    assert_eq!(check_plugin_dir(dir.path()), Vec::<String>::new());
}

#[test]
fn manifest_or_entry_symlinked_from_outside_the_directory_is_rejected() {
    let cases = [
        ("manifest.toml", "manifest.toml escapes plugin directory"),
        (
            "init.luau",
            "manifest entry 'init.luau' escapes plugin directory",
        ),
    ];
    let files: &[File] = &[("manifest.toml", MANIFEST), ("init.luau", "return {}")];
    let outside = plugin(files);
    for (linked, expected) in cases {
        let dir = plugin(files);
        fs::remove_file(dir.path().join(linked)).expect("remove file");
        std::os::unix::fs::symlink(outside.path().join(linked), dir.path().join(linked))
            .expect("symlink");
        let problems = check_plugin_dir(dir.path());
        assert!(
            problems.iter().any(|problem| problem.contains(expected)),
            "{linked}: {problems:?}"
        );
    }
}

#[test]
fn code_is_compiled_but_never_run() {
    let dir = plugin(&[
        ("manifest.toml", MANIFEST),
        ("init.luau", "error(\"ran\")\nreturn {}"),
    ]);
    assert_eq!(check_plugin_dir(dir.path()), Vec::<String>::new());
}

#[test]
fn loading_finds_what_only_running_the_code_shows() {
    let cases = [
        ("error(\"at load\")", "at load"),
        ("require(\"./missing\")", "missing"),
        ("require(\"../outside\")", "outside"),
        ("while true do end", "budget"),
    ];
    for (statement, expected) in cases {
        let script = format!("{statement}\nreturn {{ preview = function() end }}");
        let dir = plugin(&[("manifest.toml", MANIFEST), ("init.luau", &script)]);
        assert_eq!(
            check_plugin_dir(dir.path()),
            Vec::<String>::new(),
            "{statement}"
        );
        let problems = check_plugin_load(dir.path());
        assert_eq!(problems.len(), 1, "{statement}: {problems:?}");
        assert!(problems[0].contains(expected), "{statement}: {problems:?}");
    }
}

#[test]
fn loading_has_no_host_to_do_what_the_manifest_asks_for() {
    let manifest = MANIFEST.replacen("\n\n", "\ncapabilities = [\"fs\", \"process\"]\n\n", 1)
        + "\n[process]\nallowed_programs = [\"true\"]\n";
    let dir = plugin(&[("manifest.toml", &manifest), ("notes.txt", "")]);
    let own_file = dir.path().join("notes.txt");
    let cases = [
        "strata.process.run({ program = \"true\" })".to_owned(),
        format!("strata.fs.read_text({:?})", own_file.display().to_string()),
    ];
    for statement in cases {
        fs::write(
            dir.path().join("init.luau"),
            format!("{statement}\nreturn {{}}"),
        )
        .expect("write entry");
        let problems = check_plugin_load(dir.path());
        assert_eq!(problems.len(), 1, "{statement}: {problems:?}");
        assert!(
            problems[0].contains("unsupported host operation"),
            "{statement}: {problems:?}"
        );
    }
}

#[test]
fn code_that_does_not_pass_the_check_is_not_loaded() {
    let dir = plugin(&[
        ("manifest.toml", MANIFEST),
        ("init.luau", "error(\"ran\")"),
        ("locales/de.json", "[]"),
    ]);
    let problems = check_plugin_load(dir.path());
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("locales/de.json: "), "{problems:?}");
}

#[test]
fn a_translation_file_strata_would_ignore_is_a_problem() {
    let outside = plugin(&[("fr.json", "{}")]);
    let dir = plugin(&[
        ("manifest.toml", MANIFEST),
        ("init.luau", "return {}"),
        ("locales/de.json", r#"{"Example": "Beispiel"}"#),
        ("locales/es.json", r#"{"Example": 1}"#),
        ("locales/notes.txt", ""),
    ]);
    std::os::unix::fs::symlink(
        outside.path().join("fr.json"),
        dir.path().join("locales/fr.json"),
    )
    .expect("symlink");
    let problems = check_plugin_dir(dir.path());
    let named: Vec<&str> = problems
        .iter()
        .filter_map(|problem| problem.split(':').next())
        .collect();
    assert_eq!(
        named,
        ["locales/es.json", "locales/fr.json", "locales/notes.txt"],
        "{problems:?}"
    );
}

// SPDX-License-Identifier: MIT

use std::os::unix::fs::PermissionsExt;

use super::*;

const MANIFEST: &str = "schema_version = 1\nid = \"example\"\nname = \"Example Cloud\"\ndescription = \"Share links and pins for Example Cloud.\"\ncategory = \"cloud\"\nmaintainer = \"octocat\"\nruntime = \"sh\"\nentry = \"provider.sh\"\nicon = \"logo\"\n[icons]\nlogo = \"logo.png\"\n[[requirements]]\ncommand = \"example-daemon\"\npackages = { pacman = \"example\", apt = \"example-client\" }\n[[requirements]]\nmodule = \"gi\"\n";

fn png() -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".as_slice(),
        &16u32.to_be_bytes(),
        &16u32.to_be_bytes(),
        &[8, 6, 0, 0, 0],
    ]
    .concat()
}

fn files(manifest: &str) -> BTreeMap<String, Vec<u8>> {
    [
        (CATALOG_FILE, manifest.as_bytes().to_vec()),
        ("provider.sh", b"#!/bin/sh\ncat\n".to_vec()),
        ("messages.json", b"{}".to_vec()),
        ("logo.png", png()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect()
}

fn example() -> Entry {
    parse("example", files(MANIFEST)).expect("ok")
}

#[test]
fn manifest_install_security_requirements_and_bundled_i18n() {
    let entry = example();
    assert!(
        entry.name == "Example Cloud"
            && entry.category == Category::Cloud
            && entry.icon_bytes() == Some(png().as_slice())
    );
    let reqs = entry.requirements();
    let labels: Vec<_> = reqs.iter().map(Requirement::label).collect();
    assert_eq!(labels, ["sh", "example-daemon", "gi"]);
    assert_eq!(
        entry.requirements[0]
            .install_command(Some(PackageManager::Apt))
            .as_deref(),
        Some("sudo apt install example-client")
    );
    assert_eq!(
        entry.requirements[0].install_command(Some(PackageManager::Dnf)),
        None
    );
    let mut edited = files(MANIFEST);
    edited.insert("messages.json".into(), b"{\"en\":{}}".to_vec());
    assert!(
        parse("example", edited).expect("ok").hash != entry.hash && entry.hash == example().hash
    );

    assert!(
        parse("example", BTreeMap::new())
            .expect_err("err")
            .contains("catalog.toml is missing")
    );
    assert!(
        parse("other", files(MANIFEST))
            .expect_err("err")
            .contains("does not match the directory")
    );
    assert!(
        parse("Bad Id", files(MANIFEST))
            .expect_err("err")
            .contains("slug")
    );
    for (from, to, want) in [
        (
            "maintainer = \"octocat\"",
            "maintainer = \"\"",
            "GitHub username",
        ),
        (
            "category = \"cloud\"",
            "category = \"games\"",
            "catalog.toml:",
        ),
        ("entry = \"provider.sh\"", "entry = \"missing.sh\"", "entry"),
        ("icon = \"logo\"", "icon = \"badge\"", "not declared"),
        (
            "module = \"gi\"",
            "module = \"gi\"\ncommand = \"x\"",
            "exactly one command or module",
        ),
        (
            "command = \"example-daemon\"",
            "command = \"example-daemon\"\nalternatives = [\"bin/example\"]",
            "executable basename",
        ),
        (
            "pacman = \"example\"",
            "pacman = \"-rf\"",
            "invalid package name",
        ),
        (
            "runtime = \"sh\"",
            "runtime = \"/usr/bin/sh\"",
            "interpreter basename",
        ),
    ] {
        assert!(
            parse("example", files(&MANIFEST.replace(from, to)))
                .expect_err("err")
                .contains(want),
            "{want}"
        );
    }
    for reserved in ["provider.json", "catalog-install.json", "disabled"] {
        let mut m = files(MANIFEST);
        m.insert(reserved.into(), b"{}".to_vec());
        assert!(
            parse("example", m)
                .expect_err("err")
                .contains("written by Strata")
        );
    }
    let mut bad_icon = files(MANIFEST);
    bad_icon.insert("logo.png".into(), b"not a png".to_vec());
    assert!(parse("example", bad_icon).expect_err("err").contains("PNG"));

    let cfg = tempfile::tempdir().expect("ok");
    let root = cfg.path().join("strata/providers");
    assert_eq!(status(&entry, &root), Status::NotInstalled);
    let dir = install(&entry, &root).expect("ok");
    assert_eq!(
        fs::metadata(&root).expect("ok").permissions().mode() & 0o777,
        0o700
    );
    assert!(
        status(&entry, &root)
            == Status::Installed {
                update: false,
                modified: false
            }
            && file_providers::discover(&root)
                .iter()
                .any(|r| r.manifest.id == "example")
    );

    fs::write(dir.join("messages.json"), b"{\"edited\":true}").expect("ok");
    assert_eq!(
        status(&entry, &root),
        Status::Installed {
            update: false,
            modified: true
        }
    );
    let mut nf = files(MANIFEST);
    nf.remove("messages.json");
    nf.insert("strings.json".into(), b"{}".to_vec());
    let next = parse("example", nf).expect("ok");
    assert_eq!(
        status(&next, &root),
        Status::Installed {
            update: true,
            modified: true
        }
    );
    install(&next, &root).expect("ok");
    assert!(!dir.join("messages.json").exists() && dir.join("strings.json").exists());

    fs::remove_file(dir.join(RECORD_FILE)).expect("ok");
    assert!(
        status(&next, &root) == Status::Manual
            && manual_installations(&root, &[])[0].id == "example"
    );
    set_enabled(&root, "example", false).expect("ok");
    install(&next, &root).expect("ok");
    assert!(!enabled(&root, "example") && set_enabled(&root, "../example", false).is_err());
    remove(&root, "example").expect("ok");
    assert!(status(&next, &root) == Status::NotInstalled && remove(&root, "../example").is_err());

    let cat = tempfile::tempdir().expect("ok");
    for skip in ["_template", ".git", "broken"] {
        fs::create_dir(cat.path().join(skip)).expect("ok");
        fs::write(cat.path().join(skip).join(CATALOG_FILE), "junk").expect("ok");
    }
    let ex = cat.path().join("example");
    fs::create_dir(&ex).expect("ok");
    for (k, v) in files(MANIFEST) {
        fs::write(ex.join(k), v).expect("ok");
    }
    fs::write(ex.join("README.md"), "doc").expect("ok");
    assert!(
        load_directory(cat.path()) == vec![entry.clone()]
            && load_directory(&cat.path().join("missing")).is_empty()
    );

    fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).expect("ok");
    assert!(
        install(&entry, &root)
            .expect_err("err")
            .contains("writable by other users")
    );
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("ok");

    let (tf, td) = (cfg.path().join("tf"), cfg.path().join("td"));
    fs::write(&tf, b"f").expect("ok");
    fs::create_dir(&td).expect("ok");
    fs::write(
        td.join(MANIFEST_FILE),
        br#"{"version":1,"id":"linkdir","name":"L","command":["/bin/sh"]}"#,
    )
    .expect("ok");
    fs::write(root.join("strayfile"), b"x").expect("ok");
    std::os::unix::fs::symlink(&td, root.join("linkdir")).expect("ok");
    std::os::unix::fs::symlink(cfg.path().join("missing"), root.join("dangling")).expect("ok");
    assert!(manual_installations(&root, &[]).is_empty());
    for stray in ["strayfile", "linkdir", "dangling"] {
        assert!(set_enabled(&root, stray, false).is_err());
    }

    fs::write(root.join("example"), b"file").expect("ok");
    assert!(
        install(&entry, &root)
            .expect_err("err")
            .contains("not a folder")
    );
    remove(&root, "example").expect("ok");
    for target in [&tf, &td] {
        std::os::unix::fs::symlink(target, root.join("example")).expect("ok");
        assert!(
            install(&entry, &root)
                .expect_err("err")
                .contains("symbolic link")
        );
        remove(&root, "example").expect("ok");
        assert!(target.exists());
    }
    assert!(
        install(
            &Entry {
                runtime: "no-such-interp-xyz".into(),
                ..entry
            },
            &root
        )
        .expect_err("err")
        .contains("not installed")
    );

    let mut req_entry = example();
    req_entry.runtime = "python3".into();
    let req = |command: Option<&str>, alts: &[&str], module: Option<&str>| Requirement {
        command: command.map(str::to_owned),
        alternatives: alts.iter().map(|s| (*s).to_owned()).collect(),
        module: module.map(str::to_owned),
        packages: BTreeMap::new(),
    };
    req_entry.requirements.extend([
        req(None, &[], Some("no_such_mod_xyz")),
        req(None, &[], Some("json")),
        req(Some("missing-cmd"), &["sh"], None),
    ]);
    let checked = check_requirements(&req_entry);
    let pairs: Vec<_> = checked
        .iter()
        .map(|r| (r.requirement.label(), r.satisfied))
        .collect();
    assert_eq!(
        pairs,
        [
            ("python3", true),
            ("example-daemon", false),
            ("gi", checked[2].satisfied),
            ("no_such_mod_xyz", false),
            ("json", true),
            ("missing-cmd", true)
        ]
    );

    assert_eq!(bundled().len(), bundle::BUNDLED.len());
    for locale in rust_i18n::available_locales!() {
        for e in bundled().iter().filter(|_| locale != "en") {
            assert!(
                e.messages.get(&locale, &e.description).is_some(),
                "{} in {locale}",
                e.id
            );
        }
    }
}

#[test]
fn read_directory_checks_an_entry_on_disk() {
    let root = tempfile::tempdir().expect("temporary directory");
    let directory = root.path().join("example");
    fs::create_dir_all(directory.join("tests")).expect("create entry");
    for (name, bytes) in files(MANIFEST) {
        fs::write(directory.join(name), bytes).expect("write file");
    }
    fs::write(directory.join("README.md"), "# Example").expect("write readme");
    fs::write(directory.join("tests/test_provider.py"), "").expect("write test");
    assert_eq!(
        read_directory(&directory).map(|entry| entry.id),
        Ok("example".to_owned())
    );

    fs::write(directory.join("provider.json"), "{}").expect("write registration");
    assert_eq!(
        read_directory(&directory).map(|entry| entry.id),
        Err("provider.json is written by Strata at install time".to_owned())
    );
    fs::remove_file(directory.join("provider.json")).expect("remove registration");

    let big = directory.join("big.bin");
    fs::write(&big, vec![0; FILE_SIZE_LIMIT + 1]).expect("write big file");
    assert_eq!(
        read_directory(&directory).map(|entry| entry.id),
        Err(format!("big.bin exceeds {FILE_SIZE_LIMIT} bytes"))
    );
    fs::remove_file(big).expect("remove big file");

    let outside = root.path().join("outside.toml");
    fs::write(&outside, "secret =").expect("write outside file");
    fs::remove_file(directory.join(CATALOG_FILE)).expect("remove catalog");
    std::os::unix::fs::symlink(outside, directory.join(CATALOG_FILE)).expect("symlink");
    assert_eq!(
        read_directory(&directory).map(|entry| entry.id),
        Err(format!("{CATALOG_FILE} is not a regular file"))
    );
}

fn with_keys(keys: &str) -> Result<Entry, String> {
    parse("example", files(&format!("{keys}\n{MANIFEST}")))
}

#[test]
fn entries_declare_their_version_and_what_they_need() {
    let plain = example();
    assert!(plain.version.is_none() && plain.supported);

    let entry = with_keys("version = \"1.2.0\"\nprotocol = 1").expect("ok");
    assert_eq!(entry.version.as_deref(), Some("1.2.0"));
    assert!(entry.supported);

    for (keys, want) in [
        ("version = \"1.2\"", "version must be"),
        ("version = \"v1.2.0\"", "version must be"),
        ("min_strata = \"soon\"", "min_strata must be"),
        (
            "min_strata = \"1.6.0-nightly.20261201\"",
            "min_strata must be",
        ),
        ("protocol = 0", "protocol starts at 1"),
        ("sandbox = true", "unknown field `sandbox`"),
    ] {
        assert!(with_keys(keys).expect_err("err").contains(want), "{keys}");
    }
}

#[test]
fn support_needs_the_protocol_and_the_release() {
    let version = |text: &str| Version::parse(text).expect("ok");
    let (old, new) = (version("1.5.0"), version("1.6.0"));
    assert!(supports(PROTOCOL, None, Some(&old)));
    assert!(supports(PROTOCOL, Some(&new), Some(&new)));
    assert!(!supports(PROTOCOL, Some(&new), Some(&old)));
    assert!(!supports(
        PROTOCOL,
        Some(&new),
        Some(&version("1.6.0-beta.1"))
    ));
    assert!(!supports(PROTOCOL + 1, None, Some(&new)));
    assert!(supports(PROTOCOL, Some(&new), None));
    assert!(!supports(PROTOCOL + 1, None, None));
}

#[test]
fn an_entry_for_a_newer_protocol_is_listed_but_never_installed() {
    let newer = with_keys("protocol = 2\nsandbox = true").expect("ok");
    assert!(!newer.supported);

    let config = tempfile::tempdir().expect("ok");
    let root = config.path().join("strata/providers");
    assert!(
        install(&newer, &root)
            .expect_err("err")
            .contains("newer version of Strata")
    );
    assert_eq!(status(&newer, &root), Status::NotInstalled);

    install(&example(), &root).expect("ok");
    assert_eq!(
        status(&newer, &root),
        Status::Installed {
            update: false,
            modified: false
        }
    );
}

fn translated(locales: &[(&str, &str)]) -> Result<Entry, String> {
    let mut files = files(MANIFEST);
    for (name, json) in locales {
        files.insert(format!("locales/{name}"), json.as_bytes().to_vec());
    }
    parse("example", files)
}

#[test]
fn an_entry_translates_its_own_name_and_description() {
    let entry = translated(&[
        ("en.json", r#"{"Example Cloud": "Example"}"#),
        ("de.json", r#"{"Example Cloud": "Beispiel-Cloud"}"#),
    ])
    .expect("ok");
    assert_eq!(
        entry.messages.get("de", &entry.name),
        Some("Beispiel-Cloud")
    );
    assert_eq!(entry.shown_name(), "Example");
    assert_eq!(entry.shown_description(), entry.description);
    assert_ne!(entry.hash, example().hash);

    let too_long = format!(r#"{{"Example Cloud": "{}"}}"#, "x".repeat(300));
    for (name, json, want) in [
        ("de.json", "{", "locales/de.json"),
        ("de.json", r#"{"Example Cloud": ""}"#, "the name must be"),
        ("de.json", &too_long, "the name must be"),
        ("de.txt", "{}", "invalid filename"),
        ("../de.json", "{}", "invalid filename"),
    ] {
        let error = translated(&[(name, json)]).expect_err("err");
        assert!(error.contains(want), "{name}: {error}");
    }
}

#[test]
fn translations_are_read_installed_and_removed_with_their_entry() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let source = temporary.path().join("example");
    fs::create_dir_all(source.join("locales")).expect("create entry");
    let entry = translated(&[("de.json", "{}"), ("fr.json", "{}")]).expect("ok");
    for (name, bytes) in &entry.files {
        fs::write(source.join(name), bytes).expect("write file");
    }
    assert_eq!(read_directory(&source), Ok(entry.clone()));

    let root = temporary.path().join("strata/providers");
    let directory = install(&entry, &root).expect("install");
    assert_eq!(
        status(&entry, &root),
        Status::Installed {
            update: false,
            modified: false
        }
    );
    install(&translated(&[("de.json", "{}")]).expect("ok"), &root).expect("update");
    assert!(directory.join("locales/de.json").exists());
    assert!(!directory.join("locales/fr.json").exists());
    install(&example(), &root).expect("update");
    assert!(!directory.join("locales").exists());

    fs::remove_dir_all(source.join("locales")).expect("remove locales");
    std::os::unix::fs::symlink(temporary.path(), source.join("locales")).expect("link");
    assert!(
        read_directory(&source)
            .expect_err("err")
            .contains("locales is not a regular file")
    );
}

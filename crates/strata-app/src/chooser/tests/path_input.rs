// SPDX-License-Identifier: MIT

use std::{
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use rune::Tx;
use strata_core::model::Location;
use strata_fs::app::UNSUPPORTED_HOME_SHORTHAND;

use super::{
    Chosen, MODULE, accept_uris, active, chooser_request, click_node_by_key, finish_uris, open_one,
    open_req, pat_filter, set_name, spawn_chooser, upd,
};
use crate::{
    App,
    chooser::{
        ChooserPrompt, NAME_KEY, accept,
        source::{LOCAL_ONLY_REFUSAL, OUTSIDE_ROOT},
    },
    host::offscreen::Offscreen,
    portal::{ChooserKind, ChooserRequest, local_uri},
    shell,
    startup::UiThread,
    test_support::{PATIENCE, in_own_process, view::idle},
};

struct PathFixture {
    _root: tempfile::TempDir,
    start: PathBuf,
    spaced_dir: PathBuf,
    report: PathBuf,
    photo: PathBuf,
    nested: PathBuf,
    tilde_draft: PathBuf,
    home_file: PathBuf,
    outside_dir: PathBuf,
    outside_file: PathBuf,
    confined_root: PathBuf,
    confined_file: PathBuf,
    confined_escape_dir: PathBuf,
    confined_escape_file: PathBuf,
    confined_dangling_escape: PathBuf,
}

impl PathFixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let base = root.path();
        let start = base.join("start");
        let sub = start.join("sub");
        let spaced_dir = base.join("My Dir");
        let outside_dir = base.join("outside");
        let confined_root = base.join("confined");
        for dir in [&start, &sub, &spaced_dir, &outside_dir, &confined_root] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let report = spaced_dir.join("report.txt");
        let photo = spaced_dir.join("photo.png");
        let nested = sub.join("nested.txt");
        let tilde_draft = start.join("~draft.txt");
        let outside_file = outside_dir.join("secret.txt");
        let confined_file = confined_root.join("inside.txt");
        for (file, body) in [
            (&report, "report"),
            (&photo, "png"),
            (&nested, "nested"),
            (&tilde_draft, "draft"),
            (&outside_file, "secret"),
            (&confined_file, "inside"),
        ] {
            std::fs::write(file, body).unwrap();
        }
        let home_file = crate::launch::home_directory().join("chooser-path-home.txt");
        std::fs::write(&home_file, "home").unwrap();
        let confined_escape_dir = confined_root.join("escape-dir");
        let confined_escape_file = confined_root.join("escape-file.txt");
        let confined_dangling_escape = confined_root.join("dangling-escape.txt");
        symlink(&outside_dir, &confined_escape_dir).unwrap();
        symlink(&outside_file, &confined_escape_file).unwrap();
        symlink(outside_dir.join("missing.txt"), &confined_dangling_escape).unwrap();
        Self {
            _root: root,
            start,
            spaced_dir,
            report,
            photo,
            nested,
            tilde_draft,
            home_file,
            outside_dir,
            outside_file,
            confined_root,
            confined_file,
            confined_escape_dir,
            confined_escape_file,
            confined_dangling_escape,
        }
    }
}

fn save_req(dir: &Path, current_name: Option<&str>) -> ChooserRequest {
    chooser_request(
        dir.to_path_buf(),
        ChooserKind::SaveFile {
            current_name: current_name.map(Into::into),
        },
        vec![],
    )
}

fn trigger_accept(h: &mut Offscreen) {
    upd(h, accept::accept);
}

fn wait_error(h: &mut Offscreen, expected: &str) {
    assert!(
        h.run_until(PATIENCE, |h| {
            let c = active(h);
            !c.destination_check && c.error.as_deref() == Some(expected)
        }),
        "expected error {expected:?}, got {:?}",
        active(h).error
    );
}

fn open_recent(h: &mut Offscreen) {
    let recent = Location::uri("recent:///");
    h.app().open(recent.clone());
    assert!(h.run_until(PATIENCE, |h| {
        h.app().browser().active_location() == Some(recent.clone())
    }));
    idle(h);
}

fn escape_spaces(path: &Path) -> String {
    path.to_string_lossy().replace(' ', r"\ ")
}

fn file_localhost_uri(path: &Path) -> String {
    let uri = local_uri(path).unwrap();
    format!("file://localhost{}", uri.strip_prefix("file://").unwrap())
}

fn submit_open_expect_uri(ui: UiThread, start: &Path, typed: &str, expected: &Path) {
    let (mut h, chosen) = spawn_chooser(ui, "list", "", open_req(start, false, false), None);
    set_name(&mut h, typed, true);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(expected).unwrap()],
        "open input: {typed}"
    );
}

fn verify_open_valid_paths(ui: UiThread, fx: &PathFixture) {
    let plain = fx.report.to_string_lossy().into_owned();
    let escaped = escape_spaces(&fx.report);
    let dquoted = format!("\"{plain}\"");
    let squoted = format!("'{plain}'");
    let ansi_c = format!("$'{plain}'");
    let uri = local_uri(&fx.report).unwrap();
    let localhost_uri = file_localhost_uri(&fx.report);
    let tilde = format!("~/{}", fx.home_file.file_name().unwrap().to_string_lossy());
    let cases = [
        (plain, &fx.report),
        (escaped, &fx.report),
        (dquoted, &fx.report),
        (squoted, &fx.report),
        (ansi_c, &fx.report),
        (uri, &fx.report),
        (localhost_uri, &fx.report),
        (tilde, &fx.home_file),
        ("~draft.txt".into(), &fx.tilde_draft),
        ("sub/nested.txt".into(), &fx.nested),
        ("../My Dir/report.txt".into(), &fx.report),
    ];
    for (typed, expected) in cases {
        submit_open_expect_uri(ui, &fx.start, &typed, expected);
    }
}

fn verify_open_dirs(h: &mut Offscreen, chosen: &Chosen, fx: &PathFixture) {
    for typed in [
        fx.spaced_dir.to_string_lossy().into_owned(),
        format!("{}/", fx.spaced_dir.display()),
        format!("{}/.", fx.spaced_dir.display()),
    ] {
        h.app().open(Location::local(&fx.start));
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().active_location() == Some(Location::local(&fx.start))
        }));
        set_name(h, &typed, true);
        trigger_accept(h);
        let target = Location::local(&fx.spaced_dir);
        assert!(h.run_until(PATIENCE, |h| {
            !active(h).destination_check
                && h.app().browser().active_location() == Some(target.clone())
        }));
        assert!(chosen.borrow().is_none() && active(h).name.text.is_empty());
    }
}

fn verify_open_dirs_errors_and_recent(ui: UiThread, fx: &PathFixture) {
    let req = open_one(&fx.start, vec![pat_filter("Text", "*.txt")]);
    let (mut h, chosen) = spawn_chooser(ui, "list", "", req, None);
    verify_open_dirs(&mut h, &chosen, fx);

    let trailing_file = format!("{}/", fx.report.display());
    let trailing_dot_file = format!("{}/.", fx.report.display());
    let trailing_dot_uri = format!("{}/.", local_uri(&fx.report).unwrap());
    let missing_dir = format!("{}/missing/", fx.start.display());
    let missing_dot = format!("{}/missing/.", fx.start.display());
    let missing_file = format!("{}/missing.txt", fx.start.display());
    let wrong_filter = fx.photo.to_string_lossy().into_owned();
    for (typed, expected) in [
        (trailing_file, "Choose an existing, accessible file"),
        (trailing_dot_file, "Choose an existing, accessible file"),
        (trailing_dot_uri, "Choose an existing, accessible file"),
        (missing_dir, "Choose an existing, accessible file"),
        (missing_dot, "Choose an existing, accessible file"),
        (missing_file, "Choose an existing, accessible file"),
        (wrong_filter, "The file does not match the selected filter"),
        ("smb://host/share/file.txt".into(), LOCAL_ONLY_REFUSAL),
        ("smb://user:pass@host/share".into(), LOCAL_ONLY_REFUSAL),
        (
            "https://user:pass@example.com/a.png".into(),
            LOCAL_ONLY_REFUSAL,
        ),
        ("s3://bucket/key".into(), LOCAL_ONLY_REFUSAL),
        ("file://otherhost/tmp/a.txt".into(), LOCAL_ONLY_REFUSAL),
        ("//host/share".into(), LOCAL_ONLY_REFUSAL),
        ("user@host:/tmp/a.txt".into(), LOCAL_ONLY_REFUSAL),
        ("~other/file.txt".into(), UNSUPPORTED_HOME_SHORTHAND),
        ("file:///tmp/a%2Fb".into(), "Enter a valid URI."),
        (
            "user@host:path".into(),
            "Choose an existing, accessible file",
        ),
    ] {
        set_name(&mut h, &typed, true);
        trigger_accept(&mut h);
        wait_error(&mut h, expected);
        assert!(chosen.borrow().is_none() && active(&h).name.text == typed);
    }

    open_recent(&mut h);
    set_name(&mut h, "sub/nested.txt", true);
    trigger_accept(&mut h);
    wait_error(&mut h, "Choose an accessible local folder");
    assert!(chosen.borrow().is_none());

    set_name(&mut h, &fx.report.to_string_lossy(), true);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(&fx.report).unwrap()]
    );
}

fn verify_open_confined(ui: UiThread, fx: &PathFixture) {
    let (mut h, chosen) = spawn_chooser(
        ui,
        "list",
        "",
        open_req(&fx.confined_root, false, false),
        Some(fx.confined_root.clone()),
    );
    for typed in [
        fx.outside_file.to_string_lossy().into_owned(),
        fx.confined_escape_dir.to_string_lossy().into_owned(),
        fx.confined_escape_dir
            .join("secret.txt")
            .to_string_lossy()
            .into_owned(),
        fx.confined_escape_file.to_string_lossy().into_owned(),
    ] {
        set_name(&mut h, &typed, true);
        trigger_accept(&mut h);
        wait_error(&mut h, OUTSIDE_ROOT);
        assert!(chosen.borrow().is_none());
    }
    set_name(&mut h, &fx.confined_file.to_string_lossy(), true);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(&fx.confined_file).unwrap()]
    );
}

#[test]
fn open_dialog_name_field_full_paths_and_errors() {
    in_own_process(
        &format!("{MODULE}::path_input::open_dialog_name_field_full_paths_and_errors"),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let fx = PathFixture::new();
            verify_open_valid_paths(ui, &fx);
            verify_open_dirs_errors_and_recent(ui, &fx);
            verify_open_confined(ui, &fx);
        },
    );
}

fn submit_save_expect_uri(ui: UiThread, start: &Path, typed: &str, expected: &Path) {
    let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(start, Some("init.txt")), None);
    set_name(&mut h, typed, true);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(expected).unwrap()],
        "save input: {typed}"
    );
}

fn verify_save_valid_paths(ui: UiThread, fx: &PathFixture) {
    let target_plain = fx.spaced_dir.join("new-plain.txt");
    let target_escaped = fx.spaced_dir.join("new-escaped.txt");
    let target_dquoted = fx.spaced_dir.join("new-dquoted.txt");
    let target_squoted = fx.spaced_dir.join("new-squoted.txt");
    let target_ansi = fx.spaced_dir.join("new-ansi.txt");
    let target_uri = fx.spaced_dir.join("new-uri.txt");
    let target_localhost = fx.spaced_dir.join("new-localhost.txt");
    let target_home = crate::launch::home_directory().join("chooser-save-home.txt");
    let target_rel = fx.start.join("sub").join("rel-save.txt");
    let target_tilde_name = fx.start.join("~$report.docx");
    let target_scp_name = fx.start.join("user@host:notes.txt");

    let cases = [
        (target_plain.to_string_lossy().into_owned(), target_plain),
        (escape_spaces(&target_escaped), target_escaped),
        (format!("\"{}\"", target_dquoted.display()), target_dquoted),
        (format!("'{}'", target_squoted.display()), target_squoted),
        (format!("$'{}'", target_ansi.display()), target_ansi),
        (local_uri(&target_uri).unwrap(), target_uri),
        (file_localhost_uri(&target_localhost), target_localhost),
        ("~/chooser-save-home.txt".into(), target_home),
        ("~$report.docx".into(), target_tilde_name),
        ("user@host:notes.txt".into(), target_scp_name),
        ("sub/rel-save.txt".into(), target_rel),
    ];
    for (typed, expected) in cases {
        submit_save_expect_uri(ui, &fx.start, &typed, &expected);
    }
}

fn verify_save_overwrite_and_navigation(ui: UiThread, fx: &PathFixture) {
    let dangling = fx.spaced_dir.join("dangling.txt");
    symlink("/nonexistent/chooser-target", &dangling).unwrap();

    // Existing file prompts Overwrite and Replace completes with the target URI.
    {
        let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        set_name(&mut h, &fx.report.to_string_lossy(), true);
        trigger_accept(&mut h);
        assert!(h.run_until(PATIENCE, |h| matches!(
            h.app().chooser_dialog.prompt,
            Some(ChooserPrompt::Overwrite(_))
        )));
        assert!(chosen.borrow().is_none());
        click_node_by_key(&mut h, "chooser-overwrite-primary");
        assert_eq!(
            finish_uris(&mut h, &chosen),
            [local_uri(&fx.report).unwrap()]
        );
    }

    // Dangling symlink prompts Overwrite too.
    {
        let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        set_name(&mut h, &dangling.to_string_lossy(), true);
        trigger_accept(&mut h);
        assert!(h.run_until(PATIENCE, |h| matches!(
            h.app().chooser_dialog.prompt,
            Some(ChooserPrompt::Overwrite(_))
        )));
        assert!(chosen.borrow().is_none());
    }

    // Existing directory (with or without trailing `/` / `/.`) navigates, clears and focuses Name.
    let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, Some("x.txt")), None);
    for typed in [
        fx.spaced_dir.to_string_lossy().into_owned(),
        format!("{}/", fx.spaced_dir.display()),
        format!("{}/.", fx.spaced_dir.display()),
    ] {
        h.app().open(Location::local(&fx.start));
        assert!(h.run_until(PATIENCE, |h| {
            h.app().browser().active_location() == Some(Location::local(&fx.start))
        }));
        set_name(&mut h, &typed, true);
        trigger_accept(&mut h);
        let target = Location::local(&fx.spaced_dir);
        assert!(h.run_until(PATIENCE, |h| {
            !active(h).destination_check
                && h.app().browser().active_location() == Some(target.clone())
        }));
        let c = active(&h);
        assert!(
            chosen.borrow().is_none()
                && c.name.text.is_empty()
                && c.name_error.is_none()
                && c.name.focused
        );
        assert_eq!(h.runtime().presented_focus_key(), Some(NAME_KEY));
    }
}

fn verify_save_errors_and_recent(ui: UiThread, fx: &PathFixture) {
    let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);

    let trailing_file = format!("{}/", fx.report.display());
    let trailing_dot_file = format!("{}/.", fx.report.display());
    let trailing_dot_uri = format!("{}/.", local_uri(&fx.report).unwrap());
    let missing_dir = format!("{}/missing-dir/", fx.start.display());
    let missing_dot = format!("{}/missing-dir/.", fx.start.display());
    for (typed, expected, expect_name_error) in [
        (
            "https://example.com/file.txt".into(),
            "Remote links are only supported when opening files",
            true,
        ),
        ("smb://host/share/file.txt".into(), LOCAL_ONLY_REFUSAL, true),
        (
            "smb://user:pass@host/share".into(),
            LOCAL_ONLY_REFUSAL,
            true,
        ),
        (
            "https://user:pass@example.com/a.png".into(),
            LOCAL_ONLY_REFUSAL,
            true,
        ),
        ("s3://bucket/key".into(), LOCAL_ONLY_REFUSAL, true),
        (
            "file://otherhost/tmp/a.txt".into(),
            LOCAL_ONLY_REFUSAL,
            true,
        ),
        ("//host/share".into(), LOCAL_ONLY_REFUSAL, true),
        ("user@host:/tmp/a.txt".into(), LOCAL_ONLY_REFUSAL, true),
        ("~other/file.txt".into(), UNSUPPORTED_HOME_SHORTHAND, true),
        ("file:///tmp/a%2Fb".into(), "Enter a valid URI.", true),
        (
            format!("{}/bad\0name.txt", fx.start.display()),
            "Names cannot contain NUL characters",
            true,
        ),
        (trailing_file, "Choose an accessible local folder", true),
        (trailing_dot_file, "Choose an accessible local folder", true),
        (trailing_dot_uri, "Choose an accessible local folder", true),
        (missing_dir, "Choose an accessible local folder", true),
        (missing_dot, "Choose an accessible local folder", true),
        (
            format!("{}/no-such-parent/out.txt", fx.start.display()),
            "Choose an accessible local folder",
            false,
        ),
    ] {
        set_name(&mut h, &typed, true);
        trigger_accept(&mut h);
        wait_error(&mut h, expected);
        assert!(chosen.borrow().is_none(), "should not complete: {typed}");
        if expect_name_error {
            assert_eq!(active(&h).name_error.as_deref(), Some(expected), "{typed}");
            assert!(active(&h).name.focused, "{typed}");
            assert_eq!(h.runtime().presented_focus_key(), Some(NAME_KEY), "{typed}");
        }
    }
    verify_save_recent(&mut h, &chosen, fx);
}

fn verify_save_recent(h: &mut Offscreen, chosen: &Chosen, fx: &PathFixture) {
    open_recent(h);
    set_name(h, "sub/from-recent.txt", true);
    trigger_accept(h);
    wait_error(h, "Choose an accessible local folder");
    assert!(active(h).name_error.is_some() && chosen.borrow().is_none());

    let from_recent = fx.spaced_dir.join("from-recent.txt");
    set_name(h, &from_recent.to_string_lossy(), true);
    assert_eq!(accept_uris(h, chosen), [local_uri(&from_recent).unwrap()]);
}

fn verify_save_confined(ui: UiThread, fx: &PathFixture) {
    let (mut h, chosen) = spawn_chooser(
        ui,
        "list",
        "",
        save_req(&fx.confined_root, None),
        Some(fx.confined_root.clone()),
    );
    for typed in [
        fx.outside_dir
            .join("out.txt")
            .to_string_lossy()
            .into_owned(),
        fx.confined_escape_dir
            .join("out.txt")
            .to_string_lossy()
            .into_owned(),
        fx.confined_escape_dir.to_string_lossy().into_owned(),
        fx.confined_escape_file.to_string_lossy().into_owned(),
        fx.confined_dangling_escape.to_string_lossy().into_owned(),
    ] {
        set_name(&mut h, &typed, true);
        trigger_accept(&mut h);
        wait_error(&mut h, OUTSIDE_ROOT);
        assert!(chosen.borrow().is_none(), "should not complete: {typed}");
    }
    let inside_new = fx.confined_root.join("new-inside.txt");
    set_name(&mut h, &inside_new.to_string_lossy(), true);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(&inside_new).unwrap()]
    );
}

fn select_entry(h: &mut Offscreen, location: &Location) {
    let target = location.clone();
    upd(h, move |a: &mut App, tx: &mut Tx| {
        let id = shell::id_of(a, &target);
        (shell::shown_view(a).unwrap().rows.select_only)(a, (0, id), tx);
        shell::publish(a);
    });
}

fn verify_save_suggested_name_stays_in_folder(ui: UiThread, fx: &PathFixture) {
    let planted = fx.outside_dir.join("planted.txt");
    let suggested = format!("$'{}'", planted.to_string_lossy().replace('/', r"\x2f"));
    let (mut h, chosen) =
        spawn_chooser(ui, "list", "", save_req(&fx.start, Some(&suggested)), None);
    assert_eq!(
        accept_uris(&mut h, &chosen),
        [local_uri(&fx.start.join(&suggested)).unwrap()]
    );
}

fn verify_save_regressions(ui: UiThread, fx: &PathFixture) {
    let existing_sub = fx.start.join("existing_sub");
    std::fs::create_dir_all(&existing_sub).unwrap();
    let apostrophe = fx.start.join("Mom's note.txt");
    std::fs::write(&apostrophe, "hi").unwrap();

    // Plain subfolder basename still reports folder collision instead of navigating.
    {
        let (mut h, chosen): (Offscreen, Chosen) =
            spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        set_name(&mut h, "existing_sub", true);
        trigger_accept(&mut h);
        wait_error(&mut h, "A folder named “existing_sub” already exists");
        assert_eq!(
            h.app().browser().active_location(),
            Some(Location::local(&fx.start))
        );
        assert!(chosen.borrow().is_none());
    }

    // Plain basename with apostrophe stays literal and triggers Overwrite on exact file.
    {
        let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        set_name(&mut h, "Mom's note.txt", true);
        trigger_accept(&mut h);
        assert!(h.run_until(PATIENCE, |h| matches!(
            h.app().chooser_dialog.prompt,
            Some(ChooserPrompt::Overwrite(ref dest)) if dest.paths == [apostrophe.clone()]
        )));
        assert!(chosen.borrow().is_none());
    }

    // Absolute path ignores a selected subfolder in the file list; plain basename still uses it.
    let sub_loc = Location::local(&existing_sub);
    {
        let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        select_entry(&mut h, &sub_loc);
        let abs = fx.spaced_dir.join("ignores-selected-sub.txt");
        set_name(&mut h, &abs.to_string_lossy(), true);
        assert_eq!(accept_uris(&mut h, &chosen), [local_uri(&abs).unwrap()]);
    }
    {
        let (mut h, chosen) = spawn_chooser(ui, "list", "", save_req(&fx.start, None), None);
        select_entry(&mut h, &sub_loc);
        set_name(&mut h, "in-selected-sub.txt", true);
        assert_eq!(
            accept_uris(&mut h, &chosen),
            [local_uri(&existing_sub.join("in-selected-sub.txt")).unwrap()]
        );
    }
}

#[test]
fn save_dialog_name_field_full_paths_overwrite_navigation_and_regressions() {
    in_own_process(
        &format!(
            "{MODULE}::path_input::save_dialog_name_field_full_paths_overwrite_navigation_and_regressions"
        ),
        &[],
        || {
            let ui = UiThread::claim().expect("UI thread");
            let fx = PathFixture::new();
            verify_save_suggested_name_stays_in_folder(ui, &fx);
            verify_save_valid_paths(ui, &fx);
            verify_save_overwrite_and_navigation(ui, &fx);
            verify_save_errors_and_recent(ui, &fx);
            verify_save_confined(ui, &fx);
            verify_save_regressions(ui, &fx);
        },
    );
}

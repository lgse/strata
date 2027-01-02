// SPDX-License-Identifier: MIT

#[cfg(feature = "previews")]
use std::collections::HashMap;
use std::{
    cell::Cell,
    collections::HashSet,
    path::Path,
    rc::Rc,
    sync::{Arc, Mutex, mpsc::Sender},
    time::Duration,
};

use rune::{Key, Mods};
use serde_json::Value;
use strata_core::i18n::tr;
use strata_desktop::{
    build_info::{disable_updater_for_test, displayed_version, updater_enabled},
    services::package_manager::PackageManager::{Apt, Dnf, Pacman, Zypper},
};
use strata_fs::services::network_error::NetworkError;
use strata_preview::sandbox::{self, browser::WorkerSupport};

use super::{
    checks::{
        self, Check, CheckId, Finding, GROUPS, InstallHint, SandboxLauncher, Status, VfsState,
        install_hint, packages,
    },
    format,
    runner::{self, Samples},
};
use crate::{
    clipboard,
    host::offscreen::Offscreen,
    settings_dialog::tests::{assert_keyboard_stepped_aside, click, has_state, press},
    test_support::{
        PATIENCE, hosted, hosted_after,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::diagnostics::tests";

fn open_diagnostics(host: &mut Offscreen) {
    click(host, "header-settings");
    click(host, "settings-nav-diagnostics");
}

fn find_by_key<'a>(tree: &'a Value, key: &str) -> Option<&'a Value> {
    view::all(tree, &|n| n["key"] == key).into_iter().next()
}

fn names(list: &[&str]) -> HashSet<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn enabled_count(updater: bool) -> usize {
    GROUPS
        .iter()
        .flat_map(|(_, ids)| ids.iter())
        .filter(|id| checks::check_enabled(**id, updater))
        .count()
}

#[test]
fn run_populates_rows_copies_report_reruns_and_cancels_on_close() {
    hosted(
        MODULE,
        "run_populates_rows_copies_report_reruns_and_cancels_on_close",
        |mut host| {
            open_diagnostics(&mut host);
            let t = host.tree();
            assert!(
                has_state(
                    find_by_key(&t, "settings-diagnostics-copy").unwrap(),
                    "disabled"
                ) && !has_state(
                    find_by_key(&t, "settings-diagnostics-run").unwrap(),
                    "disabled"
                ) && find_by_key(&t, "settings-diagnostics-row-sandbox").is_none()
            );

            let first_run = Cell::new(true);
            let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
            let release_rx = Arc::new(Mutex::new(Some(release_rx)));
            host.app_mut().settings_dialog.diagnostics.spawner =
                Some(Rc::new(move |sender: Sender<Check>| {
                    if !first_run.replace(false) {
                        return;
                    }
                    let rx = release_rx.lock().unwrap().take();
                    let sandbox = Check::problem(CheckId::Sandbox, Finding::BubblewrapMissing)
                        .fixed_by(packages::BUBBLEWRAP)
                        .with_detail("bwrap: not found");
                    let gvfs = Check::passed(CheckId::Gvfs, Finding::GvfsRunning);
                    std::thread::spawn(move || {
                        if let Some(rx) = rx {
                            let _ = rx.recv();
                        }
                        for c in [sandbox, gvfs] {
                            let _ = sender.send(c);
                        }
                    });
                }));

            click(&mut host, "settings-diagnostics-run");
            assert!(host.app().settings_dialog.diagnostics.running);
            assert_keyboard_stepped_aside(&host);
            let t = host.tree();
            assert!(
                has_state(
                    find_by_key(&t, "settings-diagnostics-run").unwrap(),
                    "disabled"
                ) && view::text(
                    find_by_key(&t, "settings-diagnostics-summary").unwrap(),
                    "name"
                ) == tr("Running checks…")
            );

            release_tx.send(()).unwrap();
            assert!(host.run_until(PATIENCE, |h| !h.app().settings_dialog.diagnostics.running));
            idle(&mut host);

            let total = enabled_count(updater_enabled());
            let diag = &host.app().settings_dialog.diagnostics;
            assert!(
                diag.results.len() == total
                    && diag.results.contains_key(&CheckId::PdfThumbnails)
                        == cfg!(feature = "previews")
                    && diag.results.contains_key(&CheckId::AudioPlayback)
                        == cfg!(feature = "previews")
                    && diag.can_copy()
                    && diag
                        .environment
                        .iter()
                        .any(|(_, v)| v == &displayed_version())
            );
            let sb = &diag.results[&CheckId::Sandbox];
            assert!(
                sb.status == Status::Problem
                    && sb.finding == Finding::BubblewrapMissing
                    && sb.detail.as_deref() == Some("bwrap: not found")
                    && diag.results[&CheckId::Gvfs].status == Status::Passed
                    && diag.results[&CheckId::Workers].finding == Finding::NotRun
            );

            // Copy report feedback persists within 1.5s then resets.
            click(&mut host, "settings-diagnostics-copy");
            let report = clipboard::fallback_text(host.app()).unwrap().to_owned();
            assert!(report.contains("Strata ") && report.contains("bwrap: not found"));
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-diagnostics-copy").unwrap(),
                    "name"
                ),
                tr("Copied")
            );
            host.runtime().frame(0.5);
            idle(&mut host);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-diagnostics-copy").unwrap(),
                    "name"
                ),
                tr("Copied")
            );
            host.runtime().frame(2.0);
            idle(&mut host);
            assert_eq!(
                view::text(
                    find_by_key(&host.tree(), "settings-diagnostics-copy").unwrap(),
                    "name"
                ),
                tr("Copy report")
            );

            // Rerun replaces previous results cleanly.
            click(&mut host, "settings-diagnostics-run");
            assert!(host.run_until(PATIENCE, |h| !h.app().settings_dialog.diagnostics.running));
            assert_eq!(
                host.app().settings_dialog.diagnostics.results[&CheckId::Sandbox].finding,
                Finding::NotRun
            );

            // Closing Settings cancels an in-flight run and discards late results.
            let held: Arc<Mutex<Option<Sender<Check>>>> = Arc::new(Mutex::new(None));
            let cap = Arc::clone(&held);
            host.app_mut().settings_dialog.diagnostics.spawner =
                Some(Rc::new(move |s: Sender<Check>| {
                    *cap.lock().unwrap() = Some(s);
                }));
            click(&mut host, "settings-diagnostics-run");
            let old_gen = host.app().settings_dialog.diagnostics.generation;
            press(&mut host, Key::Escape, Mods::default());
            let diag = &host.app().settings_dialog.diagnostics;
            assert!(
                !host.app().settings_dialog.is_open()
                    && !diag.running
                    && diag.generation > old_gen
                    && !diag.has_run
            );
            if let Some(s) = held.lock().unwrap().take() {
                let _ = s.send(Check::passed(CheckId::Sandbox, Finding::SandboxWorks));
            }
            host.wait(Duration::from_millis(120));
            idle(&mut host);
            let diag = &host.app().settings_dialog.diagnostics;
            assert!(diag.results.is_empty() && !diag.has_run && !diag.can_copy());
        },
    );
}

#[test]
fn diagnostics_omits_update_server_when_updater_is_disabled() {
    hosted_after(
        MODULE,
        "diagnostics_omits_update_server_when_updater_is_disabled",
        disable_updater_for_test,
        |mut host| {
            open_diagnostics(&mut host);
            assert!(
                view::all(&host.tree(), &|n| view::text(n, "name").contains("GitHub")).is_empty()
            );

            host.app_mut().settings_dialog.diagnostics.spawner =
                Some(Rc::new(|s: Sender<Check>| {
                    let _ = s.send(Check::passed(CheckId::Gvfs, Finding::GvfsRunning));
                }));
            click(&mut host, "settings-diagnostics-run");
            assert!(host.run_until(PATIENCE, |h| !h.app().settings_dialog.diagnostics.running));
            idle(&mut host);

            let total = enabled_count(false);
            let diag = &host.app().settings_dialog.diagnostics;
            assert!(
                diag.results.len() == total && !diag.results.contains_key(&CheckId::UpdateServer)
            );
            let t = host.tree();
            assert!(
                find_by_key(&t, "settings-diagnostics-row-update-server").is_none()
                    && find_by_key(&t, "settings-diagnostics-row-terminal").is_some()
            );
            click(&mut host, "settings-diagnostics-copy");
            let report = clipboard::fallback_text(host.app()).unwrap().to_owned();
            assert!(!report.contains("Update server") && report.contains("Terminal"));
        },
    );
}

#[test]
fn sample_documents_render_through_the_preview_helper() {
    let samples = Samples::create().unwrap();
    let out = tempfile::tempdir().unwrap();
    for (op, input, expect_ok) in [
        ("thumbnail-image", &samples.image, true),
        ("thumbnail-pdf", &samples.pdf, cfg!(feature = "previews")),
    ] {
        let result = out.path().join(format!("{op}.png"));
        let outcome = strata_preview::sandbox_helper::run(&[
            op.into(),
            input.display().to_string(),
            result.display().to_string(),
            "256".into(),
            "software".into(),
        ]);
        if expect_ok {
            outcome.unwrap_or_else(|e| panic!("{op}: {e}"));
            assert!(
                sandbox::png_dimensions(&std::fs::read(&result).unwrap()).is_some(),
                "{op}"
            );
        } else {
            let error = outcome.expect_err("PDF thumbnails must be disabled without previews");
            assert!(error.contains("disabled"), "{op}: {error}");
        }
    }
}

#[test]
fn install_hints_evaluators_audio_mtp_i18n_and_network_checks() {
    for (pkgs, pm, want) in [
        (
            packages::GVFS_SMB,
            Some(Apt),
            Some(InstallHint::Command(
                "sudo apt install gvfs-backends".into(),
            )),
        ),
        (
            packages::FFMPEG,
            Some(Dnf),
            Some(InstallHint::Command("sudo dnf install ffmpeg-free".into())),
        ),
        (
            packages::BUBBLEWRAP,
            None,
            Some(InstallHint::Package("bubblewrap")),
        ),
        (&[][..], Some(Pacman), None),
        (
            packages::GVFS_AFC,
            Some(Zypper),
            Some(InstallHint::Command(
                "sudo zypper install gvfs-backend-afc".into(),
            )),
        ),
    ] {
        assert_eq!(install_hint(pkgs, pm), want);
    }

    let existing = std::env::current_exe().unwrap();
    assert_eq!(
        checks::preview_sandbox(
            SandboxLauncher::Bubblewrap { installed: false },
            &existing,
            || Ok(())
        )
        .finding,
        Finding::BubblewrapMissing
    );
    assert_eq!(
        checks::preview_sandbox(
            SandboxLauncher::Flatpak,
            Path::new("/nonexistent/prlimit"),
            || Ok(())
        )
        .finding,
        Finding::PrlimitMissing {
            path: "/nonexistent/prlimit".into()
        }
    );
    let failed = || Err("portal".to_owned());
    assert_eq!(
        [
            SandboxLauncher::Bubblewrap { installed: true },
            SandboxLauncher::Flatpak
        ]
        .map(|launcher| checks::preview_sandbox(launcher, &existing, failed).finding),
        [Finding::SandboxFailed, Finding::FlatpakSandboxFailed]
    );
    let flatpak = checks::workers(|| WorkerSupport::Flatpak, || Ok(()));
    assert_eq!(
        (flatpak.status, flatpak.finding),
        (Status::Passed, Finding::FlatpakWorkers)
    );
    assert_eq!(
        checks::workers(|| WorkerSupport::Flatpak, failed).finding,
        Finding::WorkersFailed
    );
    assert_eq!(
        checks::workers(|| WorkerSupport::LandlockUnavailable, || Ok(())).finding,
        Finding::LandlockUnavailable
    );
    assert_eq!(
        checks::video_thumbnails(true, false, || Ok(())).finding,
        Finding::SlowVideoThumbnails
    );
    assert_eq!(
        checks::media_previews(false, false, || Ok(())).finding,
        Finding::Missing(vec!["ffmpeg".into(), "ffprobe".into()])
    );
    assert_eq!(
        checks::folder_monitoring_for(Ok(()), Some(1024)).status,
        Status::Warning
    );
    assert_eq!(
        checks::custom_actions(0, Vec::new(), Vec::new()).finding,
        Finding::NoActions
    );

    // Audio playback outcomes and report detail formatting.
    #[cfg(feature = "previews")]
    {
        for (backend, sink) in [
            (rune::AudioBackend::PulseAudio, "PulseAudio"),
            (rune::AudioBackend::Alsa, "ALSA"),
        ] {
            let c = checks::audio_playback(Ok(backend));
            assert_eq!(
                (c.status, c.finding, c.detail),
                (
                    Status::Passed,
                    Finding::AudioOutput { sink: sink.into() },
                    None
                )
            );
        }
        let silent = checks::audio_playback(Ok(rune::AudioBackend::Silent));
        assert_eq!(
            (silent.status, &silent.finding),
            (Status::Problem, &Finding::NoAudioOutput)
        );
        let srep = format::report(
            &[],
            &HashMap::from([(CheckId::AudioPlayback, silent)]),
            None,
        );
        assert!(
            srep.contains("[Problem] Audio playback: No audio output is available.")
                && !srep.contains("\n    ")
        );
        let err = "PulseAudio: connection refused";
        let frep = format::report(
            &[],
            &HashMap::from([(
                CheckId::AudioPlayback,
                checks::audio_playback(Err(err.into())),
            )]),
            None,
        );
        assert!(frep.contains(&format!(
            "[Problem] Audio playback: No audio output is available.\n    {err}"
        )));
    }

    // KDE MTP conflict daemon resolution & all-locale i18n placeholder verification.
    let running = VfsState::Running(names(&["mtp"]));
    let kde = names(&["org.kde.kmtpd5"]);
    for (owner, session, daemon) in [
        (None, Some("5"), "kiod5"),
        (None, Some("6"), "kiod6"),
        (None, None, "kiod6"),
        (Some("kiod5\n"), Some("6"), "kiod5"),
        (Some("  \n"), Some("5"), "kiod5"),
        (Some("unexpected name"), Some("5"), "kiod5"),
    ] {
        let c = checks::mtp(&running, Some(&kde), owner, session);
        assert_eq!(
            c.finding,
            Finding::KdeMtpConflict {
                daemon: daemon.into()
            }
        );
        assert!(format::message(&c).contains(&format!("pkill -x {daemon}")));
    }
    const KEY: &str = "KDE's MTP service is also installed, and whichever claims a phone first leaves the other with no storage. If a phone appears empty, unplug it, run pkill -x %{daemon}, then reconnect it unlocked.";
    for locale in rust_i18n::available_locales!() {
        for daemon in ["kiod5", "kiod6"] {
            let rendered = rust_i18n::t!(KEY, locale = locale, daemon = daemon);
            assert!(
                rendered.contains(&format!("pkill -x {daemon}")) && !rendered.contains("%{daemon}"),
                "{locale}"
            );
        }
    }

    // Network checks skip update server when updater is disabled, emit pass/problem when enabled.
    let (tx, rx) = std::sync::mpsc::channel();
    let probed = Cell::new(false);
    runner::run_network_checks(
        false,
        || {
            probed.set(true);
            Ok(())
        },
        &tx,
    );
    assert!(!probed.get() && rx.try_recv().is_err());
    runner::run_network_checks(
        true,
        || {
            probed.set(true);
            Ok(())
        },
        &tx,
    );
    let ok = rx.try_recv().unwrap();
    assert!(probed.get() && ok.id == CheckId::UpdateServer && ok.status == Status::Passed);
    runner::run_network_checks(
        true,
        || {
            Err(NetworkError::Detail {
                text: "offline".into(),
            })
        },
        &tx,
    );
    let fail = rx.try_recv().unwrap();
    assert_eq!(
        (fail.status, fail.finding),
        (
            Status::Problem,
            Finding::ConnectionFailed(NetworkError::Detail {
                text: "offline".into()
            })
        )
    );
}

// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn directory_index_handles_budgets_fences_cancellation_symlinks_and_gio_hidden() {
    let tmp = tempfile::tempdir().expect("ok");
    let folder = tmp.path().join("folder");
    std::fs::create_dir(&folder).expect("ok");
    std::fs::write(folder.join("one"), "x").expect("ok");
    std::fs::write(folder.join("two"), "x").expect("ok");
    let alias = tmp.path().join("alias");
    std::os::unix::fs::symlink(&folder, &alias).expect("ok");
    let real = folder.canonicalize().expect("ok");
    let unrd = SearchCoverage {
        unreadable: true,
        ..Default::default()
    };
    let sec = Duration::from_secs(10);

    let run = |root: PathBuf, fenced: Option<PathBuf>, max, dt, exp| {
        let op = file_activity::begin(file_activity::OperationScope::default());
        let _f = fenced.map(|f| op.fence([f]));
        let idx = SharedIndex::new();
        build_index(
            &idx,
            vec![root],
            false,
            max,
            dt,
            &SearchExclusions::default(),
        );
        let d = idx.state.read().expect("ok");
        assert!(!d.indexing && d.items.len() <= max && d.coverage == exp);
    };
    run(
        folder.clone(),
        None,
        1,
        sec,
        SearchCoverage {
            entry_limit: true,
            ..Default::default()
        },
    );
    run(
        folder.clone(),
        None,
        10,
        Duration::ZERO,
        SearchCoverage {
            time_limit: true,
            ..Default::default()
        },
    );
    run(folder.join("missing"), None, 10, sec, unrd);
    run(folder.clone(), Some(folder.clone()), 10, sec, unrd);
    run(alias, Some(real), 10, sec, unrd);

    let cancelled = SharedIndex::new();
    cancelled.release();
    build_index(
        &cancelled,
        vec![folder],
        false,
        10,
        sec,
        &SearchExclusions::default(),
    );
    assert!(cancelled.state.read().expect("ok").items.is_empty());

    let vis = tempfile::tempdir().expect("ok");
    let rdir = vis.path().join("real");
    std::fs::create_dir(&rdir).expect("ok");
    std::os::unix::fs::symlink(&rdir, vis.path().join("alias")).expect("ok");
    std::fs::write(vis.path().join("secret.txt"), "x").expect("ok");
    std::fs::write(vis.path().join(".hidden"), "secret.txt\n").expect("ok");
    for hid in [false, true] {
        let idx = SharedIndex::new();
        build_index(
            &idx,
            vec![vis.path().to_path_buf()],
            hid,
            usize::MAX,
            sec,
            &SearchExclusions::default(),
        );
        let d = idx.state.read().expect("ok");
        assert!(d.items.iter().any(|i| i.name == "alias" && i.is_directory));
        assert_eq!(d.items.iter().any(|i| i.name == "secret.txt"), hid);
    }
}

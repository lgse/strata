// SPDX-License-Identifier: MIT

//! What this crate's tests share.

use std::{ffi::OsString, path::PathBuf};

/// Where a test run in a process of its own says that it ran.
const RAN: &str = "STRATA_TEST_RAN";

pub(crate) fn in_own_process(test: &str, run: impl FnOnce()) {
    in_own_process_with(test, [], run);
}

pub(crate) fn in_own_process_with(
    test: &str,
    extra_env: impl IntoIterator<Item = (&'static str, OsString)>,
    run: impl FnOnce(),
) {
    let own = tempfile::tempdir().expect("a folder for the marker");
    // The parent picks the place, and the child is told it.
    let marker = std::env::var_os(RAN).map_or_else(|| own.path().join("ran"), PathBuf::from);
    let mut env: Vec<(&str, OsString)> = extra_env.into_iter().collect();
    env.push((RAN, marker.as_os_str().to_owned()));
    strata_test_support::isolated_test(
        test,
        env,
        || true,
        || {
            std::fs::write(&marker, test).expect("the marker");
            run();
        },
    );
    assert!(
        marker.exists(),
        "`{test}` ran nowhere: no test of this executable has that path, so the child ran none \
         and exited well. Give the test's whole path, with every module it is in."
    );
}

#[cfg(test)]
mod tests;

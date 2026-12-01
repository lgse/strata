// SPDX-License-Identifier: MIT

use std::path::Path;

use super::{NoticeProblem, SaveSubject, save_notice_summary, save_notice_text};

#[test]
fn formats_write_and_startup_read_notices() {
    let (title, detail) = save_notice_text(
        SaveSubject::Settings,
        NoticeProblem::WriteFailed,
        Path::new("/tmp/config/strata/settings.toml"),
        "Is a directory.\nextra detail",
    );
    assert!(
        title == "Settings can't be saved"
            && detail.contains("/tmp/config/strata/settings.toml")
            && detail.contains(": Is a directory. It tries again")
            && !detail.contains("extra detail")
            && save_notice_summary() == "Changes last only until Strata closes"
    );

    let (read_title, read_detail) = save_notice_text(
        SaveSubject::FolderViews,
        NoticeProblem::UnreadableAtStartup,
        Path::new("/tmp/state/strata/folder-views.toml"),
        "Permission denied.",
    );
    assert!(
        read_title == "Folder settings file can't be read"
            && read_detail.contains("won't save over it")
            && read_detail.contains("Permission denied")
    );
}

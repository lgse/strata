// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn default_build_version_and_release_tag_are_consistent() {
    assert!(
        crate::services::Version::parse(RELEASE_TAG).is_some(),
        "{RELEASE_TAG:?}"
    );
    assert_eq!(build_kind(), BuildKind::Stable);
    assert_eq!(installed_version().to_string(), VERSION);
}

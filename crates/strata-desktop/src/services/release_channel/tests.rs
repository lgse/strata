// SPDX-License-Identifier: MIT

use super::{
    Channel, ReleaseSummary, Version, best_update, installable_releases, is_eligible,
    rollback_target,
};

fn parse(tag: &str) -> Version {
    Version::parse(tag).expect("ok")
}

fn rel(tag: &str, prerelease: bool, draft: bool, has_url: bool) -> ReleaseSummary {
    ReleaseSummary {
        tag: tag.into(),
        version: parse(tag),
        draft,
        prerelease,
        download_url: has_url.then(|| format!("https://example.invalid/{tag}")),
        published_at: None,
        notes: String::new(),
    }
}

#[test]
fn version_ordering_channel_eligibility_updates_and_rollback() {
    let ordered = [
        "0.4.9",
        "0.5.0-nightly.20260831",
        "0.5.0-nightly.20260901",
        "0.5.0-nightly.20260901.1",
        "0.5.0-nightly.20260901.1000",
        "0.5.0-alpha.1",
        "0.5.0-beta.1",
        "0.5.0-rc.1",
        "0.5.0-rc.2",
        "0.5.0",
    ];
    for w in ordered.windows(2) {
        assert!(parse(w[0]) < parse(w[1]) && parse(&format!("v{}", w[1])).to_string() == w[1]);
    }
    for bad in [
        "0.5",
        "v0.5.0-preview.1",
        "v0.5.0-alpha.0",
        "v0.5.0-rc",
        "",
        "vv0.5.0",
        "0.5.0-rc.1-extra",
    ] {
        assert!(Version::parse(bad).is_none(), "{bad}");
    }
    assert_eq!(
        ["stable", "preview", "nightly", ""].map(Channel::parse),
        [
            Channel::Stable,
            Channel::Preview,
            Channel::Nightly,
            Channel::Stable
        ]
    );

    let (fin, rc, nightly) = (
        rel("v0.5.0", false, false, true),
        rel("v0.5.0-rc.1", true, false, true),
        rel("v0.5.0-nightly.20260901", true, false, true),
    );
    assert!(!is_eligible(
        Channel::Stable,
        &rel("v0.5.0", false, true, true)
    ));
    assert!(!is_eligible(
        Channel::Stable,
        &rel("v0.5.0", false, false, false)
    ));
    assert!(!is_eligible(
        Channel::Stable,
        &rel("v0.5.0-rc.1", false, false, true)
    ));
    assert!(!is_eligible(
        Channel::Stable,
        &rel("v0.5.0", true, false, true)
    ));
    assert!(
        is_eligible(Channel::Preview, &rc)
            && !is_eligible(Channel::Preview, &nightly)
            && is_eligible(Channel::Nightly, &nightly)
    );

    let rc2 = rel("v0.5.0-rc.2", true, false, true);
    let old = rel("v0.4.0", false, false, true);
    assert!(best_update(Channel::Stable, &parse("0.4.0"), &[rc.clone(), rc2.clone()]).is_none());
    assert_eq!(
        best_update(
            Channel::Preview,
            &parse("0.5.0-rc.2"),
            &[fin.clone(), rc2.clone()]
        )
        .map(|r| r.tag.as_str()),
        Some("v0.5.0")
    );
    assert!(
        best_update(
            Channel::Stable,
            &parse("0.5.0"),
            &[old.clone(), fin.clone()]
        )
        .is_none()
    );
    assert_eq!(
        rollback_target(&[rc2.clone(), old.clone()]).map(|r| r.tag.as_str()),
        Some("v0.4.0")
    );
    assert!(rollback_target(&[rc2]).is_none());

    let pool = [
        old,
        nightly,
        fin,
        rc,
        rel("v0.5.0-beta.1", true, false, true),
        rel("v0.6.0", false, true, true),
        rel("v0.5.1", false, false, false),
        rel("0.4.0", false, false, true),
    ];
    let cases: &[(Channel, &[&str])] = &[
        (Channel::Stable, &["v0.5.0", "v0.4.0"]),
        (
            Channel::Preview,
            &["v0.5.0", "v0.5.0-rc.1", "v0.5.0-beta.1", "v0.4.0"],
        ),
        (
            Channel::Nightly,
            &[
                "v0.5.0",
                "v0.5.0-rc.1",
                "v0.5.0-beta.1",
                "v0.5.0-nightly.20260901",
                "v0.4.0",
            ],
        ),
    ];
    for &(ch, want) in cases {
        let got: Vec<_> = installable_releases(ch, &pool)
            .into_iter()
            .map(|r| r.tag.as_str())
            .collect();
        assert_eq!(got, want);
    }
}

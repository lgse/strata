// SPDX-License-Identifier: MIT

use std::{
    io::{Read, Write},
    net::TcpListener,
};

use super::{
    BuildKind, CHECK_INTERVAL, CachedReleaseNotes, Channel, DocumentBlock, NetworkError,
    RELEASE_LIST_MAX_PAGES, RELEASE_LIST_PAGE_SIZE, ReleaseNotes, ReleaseResponse, ReleaseSummary,
    UpdateCheck, UpdateCheckCache, Version, archive_name, cache_is_fresh, cached_release_notes,
    cached_releases, check_from_cache, exact_release_outcome, fetch_package_update,
    flake::stable_version_at, from_cached_release, package_update_from_response, release_choices,
    release_metadata, release_page_url, request_json_conditional, select_cached_update,
    select_update, signed_release_pages, to_cached_release, to_release_summary,
};

fn ver(tag: &str) -> Version {
    Version::parse(tag).expect("ok")
}
fn resp(json: &str) -> ReleaseResponse {
    serde_json::from_str(json).expect("ok")
}
fn asset_json(version: &str) -> String {
    let n = archive_name(version);
    format!(r#"{{"name":"{n}","browser_download_url":"https://example.invalid/{n}"}}"#)
}

#[test]
fn updates_summaries_notes_selection_pagination_and_cache() {
    for (repo, tag, pre, ok) in [
        ("0.8.1", "v0.8.2", false, false),
        ("0.8.1", "v0.8.1", false, true),
        ("0.10.0-rc.2", "v0.10.0-rc.2", true, true),
        ("0.8.2", "v0.8.2", true, false),
    ] {
        let r = resp(&format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":{pre},"assets":[{}]}}"#,
            asset_json(tag.trim_start_matches('v'))
        ));
        assert_eq!(
            matches!(
                package_update_from_response(&ver(repo), &r),
                UpdateCheck::Available { .. }
            ),
            ok
        );
    }
    assert_eq!(
        fetch_package_update(&ver("0.8.1"), || Ok(ver("0.8.1"))),
        UpdateCheck::UpToDate
    );
    assert!(
        to_release_summary(&resp(
            r#"{"tag_name":"bad","draft":false,"prerelease":false,"assets":[]}"#
        ))
        .is_none()
    );

    let rc = to_release_summary(&resp(&format!(
        r###"{{"tag_name":"v0.5.0-rc.1","draft":false,"prerelease":true,"published_at":"2026-08-01T00:00:00Z","assets":[{}],"body":"<!-- c -->\n\n## Changes\n\n- Fast"}}"###,
        asset_json("0.5.0-rc.1")
    )))
    .expect("ok");
    let meta = release_metadata(&rc);
    assert!(
        meta.version == "0.5.0-rc.1"
            && meta.kind == BuildKind::Rc
            && matches!(
                meta.note_blocks.first(),
                Some(DocumentBlock::Heading { .. })
            )
            && !format!("{:?}", meta.note_blocks).contains("&lt;!--")
    );

    let reread = |c: Option<CachedReleaseNotes>| -> CachedReleaseNotes {
        toml::from_str(&toml::to_string_pretty(&c.expect("ok")).expect("ok")).expect("ok")
    };
    let unavail = ReleaseNotes::Unavailable {
        url: release_page_url("v1.2.0-rc.1"),
    };
    let (notes, c) = exact_release_outcome("v1.2.0-rc.1", Err(ureq::Error::StatusCode(404)), 1_000);
    let c = reread(c);
    let at = 1_000 + CHECK_INTERVAL.as_secs();
    assert!(
        notes == unavail
            && cached_release_notes(c.clone(), "v1.2.0-rc.1", at - 1) == Some(unavail)
            && cached_release_notes(c, "v1.2.0-rc.1", at).is_none()
    );
    let found = resp(
        r###"{"tag_name":"v1.2.3","draft":false,"prerelease":false,"assets":[],"body":"## Changes","published_at":"2026-01-01T00:00:00Z"}"###,
    );
    let (notes, c) = exact_release_outcome("v1.2.3", Ok(found), 1_000);
    let legacy: CachedReleaseNotes = toml::from_str(
        "tag = \"v1.2.3\"\nnotes = \"## Changes\"\npublished_at = \"2026-01-01T00:00:00Z\"\n",
    )
    .expect("ok");
    assert!(
        reread(c) == legacy
            && cached_release_notes(legacy, "v1.2.3", 1_000 + 10 * CHECK_INTERVAL.as_secs())
                == Some(notes)
    );
    assert!(
        exact_release_outcome("v1.2.3", Err(ureq::Error::StatusCode(500)), 1_000)
            .1
            .is_none()
    );

    let signed_json = |v: &str, pre: bool| {
        format!(
            r#"{{"tag_name":"v{v}","draft":false,"prerelease":{pre},"assets":[{},{{"name":"strata-update-manifest.json","browser_download_url":"https://x/m"}},{{"name":"strata-update-manifest.signatures.json","browser_download_url":"https://x/s"}}]}}"#,
            asset_json(v)
        )
    };
    let responses: Vec<ReleaseResponse> = serde_json::from_str(&format!(
        r#"[{},{},{{"tag_name":"v0.4.0","draft":false,"prerelease":false,"assets":[{}]}},{}]"#,
        signed_json("0.6.0-nightly.20260901", true),
        signed_json("0.5.0", false),
        asset_json("0.4.0"),
        signed_json("0.4.1", false)
    ))
    .expect("ok");
    let choices = release_choices(Channel::Nightly, &responses);
    let tags: Vec<_> = choices.iter().map(|c| c.release.tag.as_str()).collect();
    assert_eq!(tags, ["v0.6.0-nightly.20260901", "v0.5.0", "v0.4.1"]);
    let summaries: Vec<_> = responses.iter().filter_map(to_release_summary).collect();
    assert!(
        matches!(select_update(Channel::Preview, &ver("0.5.0-rc.2"), &summaries), UpdateCheck::Available { release, .. } if release.tag == "v0.5.0")
    );

    let (full, max_p) = (
        RELEASE_LIST_PAGE_SIZE as usize,
        RELEASE_LIST_MAX_PAGES as usize,
    );
    let mk_page = |len: usize, signed: bool| -> Vec<ReleaseResponse> {
        let m = if signed {
            r#"{"name":"strata-update-manifest.json","browser_download_url":"https://x/m"},{"name":"strata-update-manifest.signatures.json","browser_download_url":"https://x/s"}"#
        } else {
            ""
        };
        let item =
            format!(r#"{{"tag_name":"v0.1.0","draft":false,"prerelease":false,"assets":[{m}]}}"#);
        serde_json::from_str(&format!("[{}]", vec![item; len].join(","))).expect("ok")
    };
    for (pages, want) in [
        (vec![Ok((full, true)), Ok((3, true))], Ok((2, full + 3))),
        (vec![Ok((full, true)), Ok((full, false))], Ok((2, 2 * full))),
        (vec![Ok((full, true)); max_p + 1], Ok((max_p, max_p * full))),
        (
            vec![Ok((full, true)), Err("rate limited")],
            Err("rate limited"),
        ),
    ] {
        let mut n = 0;
        let res = signed_release_pages(|p| {
            n += 1;
            assert_eq!(p as usize, n);
            pages[n - 1].map(|(l, s)| mk_page(l, s))
        });
        assert_eq!(res.map(|v| (n, v.len())), want);
    }

    let mk = |ch: Channel, at| UpdateCheckCache {
        channel: ch.as_str().into(),
        checked_at: at,
        etag: None,
        releases: vec![],
        legacy_error: None,
        failure: None,
    };
    let c = mk(Channel::Stable, 1_000);
    assert!(cache_is_fresh(
        &c,
        Channel::Stable,
        false,
        1_000 + CHECK_INTERVAL.as_secs() - 1
    ));
    assert!(
        !cache_is_fresh(&c, Channel::Stable, false, 1_000 + CHECK_INTERVAL.as_secs())
            && !cache_is_fresh(&c, Channel::Stable, true, 1_000)
            && !cache_is_fresh(&c, Channel::Preview, false, 1_000)
    );

    let s = ReleaseSummary {
        tag: "v0.8.0".into(),
        version: ver("v0.8.0"),
        draft: false,
        prerelease: false,
        download_url: Some("https://x/a".into()),
        published_at: Some("2026-01-01T00:00:00Z".into()),
        notes: "N".into(),
    };
    assert_eq!(
        from_cached_release(&to_cached_release(&s)).expect("ok").tag,
        "v0.8.0"
    );
    let mut check = select_update(Channel::Stable, &ver("v0.7.0"), std::slice::from_ref(&s));
    if let UpdateCheck::Available { release, .. } = &mut check {
        release.commit = Some("0123456789abcdef".into());
    }
    assert!(
        matches!(select_cached_update(Channel::Stable, &ver("v0.7.0"), &cached_releases(&[s], &check)), UpdateCheck::Available { release, .. } if release.commit.as_deref() == Some("0123456789abcdef"))
    );

    let mut fc = mk(Channel::Stable, 1_000);
    fc.failure = Some(NetworkError::from_ureq(&ureq::Error::Io(
        std::io::Error::from_raw_os_error(libc::ECONNREFUSED),
    )));
    let fc: UpdateCheckCache =
        toml::from_str(&toml::to_string_pretty(&fc).expect("ok")).expect("ok");
    assert!(
        cache_is_fresh(&fc, Channel::Stable, false, 1_000)
            && matches!(check_from_cache(&fc, Channel::Stable, &ver("v0.8.0")), UpdateCheck::Failed(m) if m.contains("refused"))
    );
    let legacy_err: UpdateCheckCache =
        toml::from_str("channel = \"stable\"\nchecked_at = 1000\nerror = \"old\"\n").expect("ok");
    assert!(!cache_is_fresh(&legacy_err, Channel::Stable, false, 1_000));

    let listener = TcpListener::bind("127.0.0.1:0").expect("ok");
    let addr = listener.local_addr().expect("ok");
    let h = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().expect("ok");
        let _ = s.read(&mut [0u8; 1024]);
        let _ = s.write_all(
            b"HTTP/1.1 304 Not Modified\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    });
    assert!(
        request_json_conditional::<serde_json::Value>(&format!("http://{addr}"), Some("\"etag\""))
            .expect("ok")
            .is_none()
    );
    h.join().expect("ok");
}

fn serve_once(status: &str, body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("ok");
    let addr = listener.local_addr().expect("ok");
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("ok");
        let _ = stream.read(&mut [0u8; 1024]);
        let _ = stream.write_all(response.as_bytes());
    });
    format!("http://{addr}/Cargo.toml")
}

#[test]
fn a_nix_install_reads_the_release_on_the_flake_stable_branch() {
    let manifest =
        "[workspace]\nmembers = []\n\n[package]\nname = \"strata\"\nversion = \"1.6.0\"\n";
    assert_eq!(
        stable_version_at(&serve_once("200 OK", manifest)),
        Ok(Some(ver("1.6.0")))
    );
    // No stable release has created the branch yet: nothing to move to, and not a failure.
    assert_eq!(
        stable_version_at(&serve_once("404 Not Found", "")),
        Ok(None)
    );
    for (status, body) in [
        ("200 OK", "[workspace]\nmembers = []\n"),
        ("200 OK", "[package]\nversion = \"soon\"\n"),
        ("500 Internal Server Error", ""),
    ] {
        assert!(stable_version_at(&serve_once(status, body)).is_err());
    }
}

// SPDX-License-Identifier: MIT

use std::io::Write;

use ring::signature::KeyPair;
use serde_json::{Value, json};

use super::*;

const FIXTURE: &[u8] =
    include_bytes!("../../../../../../tests/fixtures/signed-update/strata-update-manifest.json");
const SIGNATURES: &[u8] = include_bytes!(
    "../../../../../../tests/fixtures/signed-update/strata-update-manifest.signatures.json"
);
const PUBLIC: &str = include_str!("../../../../../../tests/fixtures/signed-update/public-key.hex");
const CONTENT: &[u8] = b"strata update fixture\n";

fn request() -> InstallRequest {
    let name = crate::services::update_check::archive_name("0.12.0");
    InstallRequest {
        tag: "v0.12.0".into(),
        advertised_url: format!("{}/v0.12.0/{name}", super::super::RELEASE_DOWNLOAD_ROOT),
        asset_name: name,
    }
}

fn signed(bytes: &[u8], seeds: &[u8]) -> Vec<u8> {
    let sigs: Vec<_> = seeds
        .iter()
        .map(|s| {
            let k = signature::Ed25519KeyPair::from_seed_unchecked(&[*s; 32]).expect("ok");
            json!({
                "key_id": hex::encode(digest::digest(&digest::SHA256, k.public_key().as_ref())),
                "signature": hex::encode(k.sign(&[DOMAIN, bytes].concat()).as_ref())
            })
        })
        .collect();
    serde_json::to_vec(&json!({"schema": 1, "signatures": sigs})).expect("ok")
}

fn checked(bytes: &[u8], sigs: &[u8]) -> Result<VerifiedRelease, String> {
    authenticate_with_keys(bytes, sigs, &request(), &[PUBLIC.trim()])
}

#[test]
fn manifest_authentication_tamper_rejection_and_prepare_release() {
    let rel = checked(FIXTURE, SIGNATURES).expect("ok");
    assert_eq!(rel.archive_size(), CONTENT.len() as u64);
    let dir = tempfile::tempdir().expect("ok");
    let arc = dir.path().join("archive");
    std::fs::write(&arc, CONTENT).expect("ok");
    rel.verify_archive(&arc, &InstallCancel::new()).expect("ok");
    std::fs::write(
        dir.path().join("SOURCE_COMMIT"),
        format!("{}\n", "a".repeat(40)),
    )
    .expect("ok");
    rel.verify_source_commit(dir.path()).expect("ok");

    let prod_keys: Vec<String> = serde_json::from_str(TRUSTED_KEYS_JSON).expect("ok");
    assert!(
        !prod_keys.is_empty()
            && prod_keys.iter().all(|k| lower_hex(k, 64))
            && !prod_keys.iter().any(|k| k == PUBLIC.trim())
    );
    assert!(authenticate(FIXTURE, SIGNATURES, &request()).is_err());

    let mut mod_bytes = FIXTURE.to_vec();
    mod_bytes.push(b' ');
    let mut corrupt: Value = serde_json::from_slice(SIGNATURES).expect("ok");
    corrupt["signatures"][0]["signature"] = json!("00".repeat(64));
    for (b, s) in [
        (mod_bytes.as_slice(), SIGNATURES),
        (FIXTURE, &signed(FIXTURE, &[8])),
        (FIXTURE, b"{\"schema\":1,\"signatures\":[]}"),
        (FIXTURE, &serde_json::to_vec(&corrupt).expect("ok")),
        (FIXTURE, b"not JSON"),
        (&vec![0; MAX_MANIFEST_BYTES as usize + 1], SIGNATURES),
        (FIXTURE, &vec![0; MAX_SIGNATURES_BYTES as usize + 1]),
    ] {
        assert!(checked(b, s).is_err());
    }

    // Key rotation accepts either pinned key; never trusts embedded public_key.
    let new_pub = hex::encode(
        signature::Ed25519KeyPair::from_seed_unchecked(&[8; 32])
            .expect("ok")
            .public_key(),
    );
    let both = signed(FIXTURE, &[7, 8]);
    assert!(
        checked(FIXTURE, &both).is_ok()
            && authenticate_with_keys(FIXTURE, &both, &request(), &[&new_pub]).is_ok()
    );
    assert!(authenticate_with_keys(FIXTURE, &both, &request(), &[]).is_err());
    let mut self_pub: Value = serde_json::from_slice(&signed(FIXTURE, &[8])).expect("ok");
    self_pub["public_key"] = json!(new_pub);
    assert!(checked(FIXTURE, &serde_json::to_vec(&self_pub).expect("ok")).is_err());

    let check_mut = |mutate: &dyn Fn(&mut Value)| {
        let mut m: Value = serde_json::from_slice(FIXTURE).expect("ok");
        mutate(&mut m);
        let b = serde_json::to_vec(&m).expect("ok");
        assert!(checked(&b, &signed(&b, &[7])).is_err());
    };
    for (f, v) in [
        ("schema", json!(2)),
        ("repository", json!("attacker/strata")),
        ("tag", json!("v0.11.2")),
        ("source_commit", json!("main")),
        ("source_commit", json!("A".repeat(40))),
        ("artifacts", json!([])),
        ("unknown", json!(true)),
    ] {
        check_mut(&|m| m[f] = v.clone());
    }
    for (f, v) in [
        ("name", json!("../strata.tar.gz")),
        ("target", json!("wrong-arch")),
        ("size", json!(0)),
        ("size", json!(MAX_UPDATE_ARCHIVE_BYTES + 1)),
        ("size", json!(-1)),
        ("sha256", json!("abcdef")),
        ("sha256", json!("A".repeat(64))),
    ] {
        check_mut(&|m| m["artifacts"][0][f] = v.clone());
    }
    check_mut(&|m| {
        let d = m["artifacts"][0].clone();
        m["artifacts"].as_array_mut().expect("ok").push(d);
    });
    check_mut(&|m| {
        m["artifacts"]
            .as_array_mut()
            .expect("ok")
            .retain(|a| a["name"] != request().asset_name)
    });
    let dup = std::str::from_utf8(FIXTURE).expect("ok").replacen(
        "\"schema\":1",
        "\"schema\":1,\"schema\":1",
        1,
    );
    assert!(checked(dup.as_bytes(), &signed(dup.as_bytes(), &[7])).is_err());

    for bytes in [
        b"different bytes here!\n".as_slice(),
        &CONTENT[..3],
        b"strata update fixture\nextra",
    ] {
        std::fs::write(&arc, bytes).expect("ok");
        assert!(
            rel.verify_archive(&arc, &InstallCancel::new()).is_err()
                && std::fs::read(&arc).expect("ok") == bytes
        );
    }
    let cancel = InstallCancel::new();
    cancel.cancel();
    assert!(matches!(
        rel.verify_archive(&arc, &cancel),
        Err(InstallStop::Cancelled)
    ));
    for bad_src in [
        "b".repeat(40),
        "a".repeat(40) + &" ".repeat(200),
        String::new(),
    ] {
        std::fs::write(dir.path().join("SOURCE_COMMIT"), bad_src).expect("ok");
        assert!(rel.verify_source_commit(dir.path()).is_err());
    }

    let pack = |dir: &Path, src: &str| {
        let path = dir.join("release.tar.gz");
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
            File::create(&path).expect("ok"),
            flate2::Compression::fast(),
        ));
        let bin = std::fs::read("/bin/true").expect("ok");
        let pkg = request().asset_name.trim_end_matches(".tar.gz").to_owned();
        for (name, data) in [
            ("strata", bin.as_slice()),
            ("SOURCE_COMMIT", src.as_bytes()),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o644);
            b.append_data(&mut h, format!("{pkg}/{name}"), data)
                .expect("ok");
        }
        b.into_inner().expect("ok").finish().expect("ok");
        let bytes = std::fs::read(&path).expect("ok");
        let mut m: Value = serde_json::from_slice(FIXTURE).expect("ok");
        for a in m["artifacts"].as_array_mut().expect("ok") {
            if a["name"] == request().asset_name {
                a["size"] = json!(bytes.len());
                a["sha256"] = json!(hex::encode(digest::digest(&digest::SHA256, &bytes)));
            }
        }
        let mb = serde_json::to_vec(&m).expect("ok");
        (path, checked(&mb, &signed(&mb, &[7])).expect("ok"))
    };
    let prep = |d: &Path, arc: &Path, rel: &VerifiedRelease| {
        super::super::prepare_release_binary(&request(), rel, arc, d, &InstallCancel::new())
    };

    let d1 = tempfile::tempdir().expect("ok");
    let (arc, rel) = pack(d1.path(), &"a".repeat(40));
    let installed = d1.path().join("installed");
    std::fs::write(&installed, b"prev").expect("ok");
    let (pkg, staged) = prep(d1.path(), &arc, &rel).expect("ok");
    assert!(pkg.join("strata").is_file() && std::fs::read(&installed).expect("ok") == b"prev");
    staged.persist(&installed).expect("ok");
    super::super::confirm_replacement(&installed).expect("ok");

    let d2 = tempfile::tempdir().expect("ok");
    let (arc2, rel2) = pack(d2.path(), &"a".repeat(40));
    std::fs::OpenOptions::new()
        .write(true)
        .open(&arc2)
        .expect("ok")
        .write_all(b"bad")
        .expect("ok");
    assert!(prep(d2.path(), &arc2, &rel2).is_err() && !d2.path().join("extracted").exists());

    let d3 = tempfile::tempdir().expect("ok");
    let (arc3, rel3) = pack(d3.path(), &"b".repeat(40));
    assert!(prep(d3.path(), &arc3, &rel3).is_err());
    assert!(!std::fs::read_dir(d3.path()).expect("ok").any(|e| {
        e.expect("ok")
            .path()
            .extension()
            .is_some_and(|x| x == "tmp")
    }));
}

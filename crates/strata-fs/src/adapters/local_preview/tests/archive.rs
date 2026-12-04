// SPDX-License-Identifier: MIT

use super::*;
use crate::services::{ArchiveDirectory, ArchiveFormat, ArchiveNode, ArchivePreviewTree};

const DAMAGED_ARCHIVE_MESSAGE: &str = "This file is not a valid archive or is damaged.";

fn tree(children: Vec<ArchiveNode>, file_count: usize) -> ArchivePreviewTree {
    ArchivePreviewTree {
        root: ArchiveDirectory {
            name: String::new(),
            children,
        },
        file_count,
    }
}

fn list_direct(
    path: &Path,
    operation: ParseOperation,
    _: i32,
    _: MediaPreviewBackend,
    _: &Cancellation,
) -> Result<crate::sandbox::ParseOutput, String> {
    let ParseOperation::ArchiveList { format, password } = operation else {
        panic!("expected ArchiveList")
    };
    let result = crate::adapters::local_operations::list_archive_entries_direct(
        path,
        format,
        password.as_ref().map(crate::services::SecretString::expose),
        &std::sync::atomic::AtomicBool::new(false),
    );
    Ok(parse_output(
        crate::sandbox::archive_listing::encode_archive_result(&result),
        0,
        0,
    ))
}

fn load_archive(path: &Path, name: &str, password: Option<&str>) -> PreviewEvent {
    let req = PreviewRequest {
        archive_password: password.map(|p| crate::services::SecretString::new(p.to_owned())),
        ..preview_request(crate::model::Location::local(path), name)
    };
    let context = glib::MainContext::default();
    let _owner = context.acquire().expect("owner");
    let mut events = load_until_first_event(&software_provider(), &context, req, list_direct);
    assert_eq!(events.len(), 1);
    events.pop().expect("event")
}

#[test]
fn archive_previews_list_trees_unlock_passwords_and_report_errors() {
    crate::test_support::isolated_test(
        "adapters::local_preview::tests::archive::archive_previews_list_trees_unlock_passwords_and_report_errors",
        || {
            let root = tempfile::tempdir().expect("dir");

            // Plain zip builds sorted preview tree.
            let zip_path = root.path().join("sample.zip");
            let mut zw = zip::ZipWriter::new(fs::File::create(&zip_path).expect("zip"));
            let _ = zw.start_file("a.txt", zip::write::SimpleFileOptions::default());
            let _ = std::io::Write::write_all(&mut zw, b"hello");
            let _ = zw.start_file("folder/b.txt", zip::write::SimpleFileOptions::default());
            let _ = std::io::Write::write_all(&mut zw, b"abc");
            zw.finish().expect("finish zip");
            let expected = tree(
                vec![
                    ArchiveNode::Directory(ArchiveDirectory {
                        name: "folder".into(),
                        children: vec![ArchiveNode::File {
                            name: "b.txt".into(),
                            size: 3,
                        }],
                    }),
                    ArchiveNode::File {
                        name: "a.txt".into(),
                        size: 5,
                    },
                ],
                2,
            );
            assert!(
                matches!(load_archive(&zip_path, "sample.zip", None), PreviewEvent::Ready(p) if p.content == PreviewContent::Archive { tree: expected })
            );

            // Corrupt zip fails with damaged message.
            let fake = root.path().join("fake.zip");
            fs::write(&fake, b"PK\x03\x04\0\0\0\0not a zip archive").expect("fake");
            assert!(
                matches!(load_archive(&fake, "fake.zip", None), PreviewEvent::Failed { message, .. } if message == DAMAGED_ARCHIVE_MESSAGE)
            );

            // Encrypted zip prompts for password, unlocks with right password, rejects wrong/empty.
            let src = root.path().join("folder");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("item.txt"), b"contents").expect("item");
            let enc_zip = root.path().join("secret.zip");
            crate::adapters::local_operations::write_compression_fixture(
                &enc_zip,
                &[src],
                ArchiveFormat::Zip,
                Some("s3cret"),
            )
            .expect("enc");
            assert!(
                matches!(load_archive(&enc_zip, "secret.zip", None), PreviewEvent::NeedsPassword { entry, .. } if entry.native_name == "secret.zip")
            );
            assert!(
                matches!(load_archive(&enc_zip, "secret.zip", Some("s3cret")), PreviewEvent::Ready(p) if matches!(p.content, PreviewContent::Archive { .. }))
            );
            for bad in ["wrong", ""] {
                assert!(
                    matches!(load_archive(&enc_zip, "secret.zip", Some(bad)), PreviewEvent::Failed { message, .. } if message == crate::services::INCORRECT_ARCHIVE_PASSWORD)
                );
            }

            // Unsupported archive listing reports unsupported message.
            let context = glib::MainContext::default();
            let _owner = context.acquire().expect("owner");
            let events = load_until_first_event(
                &software_provider(),
                &context,
                preview_request(crate::model::Location::local(&fake), "fake.zip"),
                |_, _, _, _, _| {
                    let listing = crate::adapters::local_operations::ArchiveListing {
                        status:
                            crate::adapters::local_operations::ArchiveListingStatus::Unsupported,
                        entries: Vec::new(),
                    };
                    Ok(parse_output(
                        crate::sandbox::archive_listing::encode_archive_result(&Ok(listing)),
                        0,
                        0,
                    ))
                },
            );
            assert!(
                matches!(events.as_slice(), [PreviewEvent::Failed { message, .. }] if message == crate::adapters::ARCHIVE_UNSUPPORTED_MESSAGE)
            );
        },
    );
}

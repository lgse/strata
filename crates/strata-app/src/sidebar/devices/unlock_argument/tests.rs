// SPDX-License-Identifier: MIT

use super::{DriveIdentity, Resolution, UnlockTarget, VolumeIdentity, classify};

const COMPACT: &str = "0123456789abcdef0123456789abcdef";
const HYPHENATED: &str = "01234567-89ab-cdef-0123-456789abcdef";

fn volume(
    device: &str,
    uuid: Option<&str>,
    crypto: Option<&str>,
    encrypted: bool,
) -> VolumeIdentity {
    VolumeIdentity {
        unix_device: Some(device.to_owned()),
        uuid: uuid.map(str::to_owned),
        crypto_uuid: crypto.map(str::to_owned),
        encrypted,
    }
}

#[test]
fn an_operand_is_a_device_path_or_a_luks_uuid() {
    assert!(UnlockTarget::parse("/dev/sdb1").is_some());
    assert_eq!(
        UnlockTarget::parse(COMPACT),
        UnlockTarget::parse(HYPHENATED)
    );
    for operand in ["", "sdb1", "not-a-uuid", "0123"] {
        assert_eq!(UnlockTarget::parse(operand), None, "{operand:?}");
    }
}

#[test]
fn a_target_names_its_encrypted_volume_or_password_drive() {
    let drive = [DriveIdentity {
        unix_device: Some("/dev/sdb".to_owned()),
        uuid: Some(COMPACT.to_owned()),
    }];
    let cases: [(&str, Vec<VolumeIdentity>, &[DriveIdentity], Resolution); 7] = [
        (
            "/dev/sdb1",
            vec![
                volume("/dev/sda1", None, None, false),
                volume("/dev/sdb1", Some(HYPHENATED), None, true),
            ],
            &[],
            Resolution::EncryptedVolume(1),
        ),
        (
            COMPACT,
            vec![volume("/dev/sdb1", Some(HYPHENATED), None, true)],
            &[],
            Resolution::EncryptedVolume(0),
        ),
        (
            COMPACT,
            vec![volume("/dev/sdb1", None, Some(HYPHENATED), true)],
            &[],
            Resolution::EncryptedVolume(0),
        ),
        ("/dev/sdb", vec![], &drive, Resolution::PasswordDrive(0)),
        (HYPHENATED, vec![], &drive, Resolution::PasswordDrive(0)),
        (
            "/dev/sdb1",
            vec![volume("/dev/sdb1", Some(HYPHENATED), None, false)],
            &[],
            Resolution::NotEncrypted,
        ),
        (
            "/dev/sdz9",
            vec![volume("/dev/sdb1", None, None, true)],
            &drive,
            Resolution::Unmatched,
        ),
    ];
    for (operand, volumes, drives, expected) in cases {
        let target = UnlockTarget::parse(operand).expect("operand");
        assert_eq!(classify(&target, &volumes, drives), expected, "{operand}");
    }
}

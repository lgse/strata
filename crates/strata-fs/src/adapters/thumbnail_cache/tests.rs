// SPDX-License-Identifier: MIT

use std::{
    ffi::OsString,
    os::unix::{
        ffi::OsStringExt,
        fs::{PermissionsExt, symlink},
    },
    path::{Path, PathBuf},
};

use super::{
    cache_key, ensure_cache_dir, lookup, normalize_to_canonical, png_dimensions, private_volumes,
    read_thumb_tags, remove_private_volume_thumbnails, set_cache_dir_override, shared_cache_dir,
    store,
};
use crate::test_support::TestMutex;

static CACHE_TEST_LOCK: TestMutex = TestMutex::new();

struct BucketGuard {
    _lock: std::sync::MutexGuard<'static, ()>,
    previous_umask: Option<u32>,
}

impl BucketGuard {
    fn unique(label: &str) -> (Self, PathBuf) {
        let lock = CACHE_TEST_LOCK
            .lock()
            .expect("the cache test lock should not be poisoned");
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the system clock should be after the Unix epoch")
            .as_nanos();
        let bucket = std::env::temp_dir().join(format!(
            "strata-thumb-cache-{label}-{unique}-{}",
            std::process::id()
        ));
        let bucket = bucket.join("thumbnails").join("large");
        set_cache_dir_override(Some(bucket.clone()));
        (
            Self {
                _lock: lock,
                previous_umask: None,
            },
            bucket,
        )
    }

    fn permissive_umask(&mut self) {
        let previous = rustix::process::umask(rustix::fs::Mode::from_bits_truncate(0o022));
        self.previous_umask = Some(previous.bits());
    }
}

impl Drop for BucketGuard {
    fn drop(&mut self) {
        set_cache_dir_override(None);
        if let Some(mask) = self.previous_umask.take() {
            rustix::process::umask(rustix::fs::Mode::from_bits_truncate(mask));
        }
    }
}

fn unique_source(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock should be after the Unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "strata-thumb-source-{label}-{unique}-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("the source dir should exist");
    dir
}

fn solid_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbImage::from_pixel(width, height, image::Rgb([0x80, 0x40, 0x20]))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("a solid test PNG should encode");
    bytes
}

fn with_text(png: &[u8], keyword: &str, value: &str) -> Vec<u8> {
    let payload = [keyword.as_bytes(), b"\0", value.as_bytes()].concat();
    let mut crc = flate2::Crc::new();
    crc.update(b"tEXt");
    crc.update(&payload);
    let chunk = [
        &(payload.len() as u32).to_be_bytes()[..],
        b"tEXt",
        &payload,
        &crc.sum().to_be_bytes(),
    ]
    .concat();
    let iend = png.len() - 12;
    [&png[..iend], &chunk, &png[iend..]].concat()
}

fn solid_rgba_png(width: u32, height: u32, pixel: [u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbaImage::from_pixel(width, height, image::Rgba(pixel))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("a solid RGBA test PNG should encode");
    bytes
}

fn png_ihdr_stub(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&13u32.to_be_bytes());
    bytes.extend_from_slice(b"IHDR");
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 2, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0]);
    bytes
}

fn png_contains_chunk(png: &[u8], target: &[u8; 4]) -> bool {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let Some(mut position) =
        (png.get(..SIGNATURE.len()) == Some(SIGNATURE)).then_some(SIGNATURE.len())
    else {
        return false;
    };
    while let Some(header) = png.get(position..position + 8) {
        let length = u32::from_be_bytes(header[..4].try_into().expect("4-byte length")) as usize;
        if &header[4..8] == target {
            return true;
        }
        let Some(next) = position
            .checked_add(8)
            .and_then(|end| end.checked_add(length))
            .and_then(|end| end.checked_add(4))
        else {
            return false;
        };
        if next > png.len() || &header[4..8] == b"IEND" {
            break;
        }
        position = next;
    }
    false
}

fn stored_dimensions(bucket: &Path, path: &Path) -> Option<(u32, u32)> {
    let (_, name) = cache_key(path)?;
    let bytes = std::fs::read(bucket.join(name)).ok()?;
    png_dimensions(&bytes)
}

#[test]
fn cache_key_matches_the_thumbnail_spec_name_for_a_local_path() {
    assert_eq!(
        cache_key(Path::new("/home/kaperala/picture.jpg")),
        Some((
            "file:///home/kaperala/picture.jpg".to_owned(),
            "aca2162ac461307f56a89d41dccb4fde.png".to_owned(),
        ))
    );
}

#[test]
fn tag_reader_rejects_non_png_and_truncation() {
    assert_eq!(read_thumb_tags(b"definitely not a png"), None);
    assert_eq!(read_thumb_tags(b"\x89PNG\r\n\x1a\n"), None);
    assert_eq!(read_thumb_tags(b"\x89PNG\r\n\x1a\n\x00\x00"), None);
}

#[test]
fn tag_reader_reads_a_minimal_tagged_png() {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(&[0, 0, 0, 0]);
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&[0, 0, 0, 0]);
    let text = b"Thumb::URI\0file:///x/y.png";
    png.extend_from_slice(&(text.len() as u32).to_be_bytes());
    png.extend_from_slice(b"tEXt");
    png.extend_from_slice(text);
    png.extend_from_slice(&[0, 0, 0, 0]);
    let mut mtime = b"Thumb::MTime\0".to_vec();
    mtime.extend_from_slice(b"12345678");
    png.extend_from_slice(&(mtime.len() as u32).to_be_bytes());
    png.extend_from_slice(b"tEXt");
    png.extend_from_slice(&mtime);
    png.extend_from_slice(&[0, 0, 0, 0]);
    png.extend_from_slice(&[0, 0, 0, 0]);
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&[0, 0, 0, 0]);
    assert_eq!(
        read_thumb_tags(&png).map(|tags| (tags.uri, tags.mtime)),
        Some(("file:///x/y.png".to_owned(), "12345678".to_owned()))
    );
}

#[test]
fn stored_entries_are_canonical_large() {
    let (_guard, bucket) = BucketGuard::unique("canonical");
    let source = unique_source("canonical");
    let path = source.join("photo.jpg");
    std::fs::write(&path, b"source").expect("the fixture should be written");

    store(&path, 111, &solid_png(300, 200));
    assert_eq!(stored_dimensions(&bucket, &path), Some((256, 171)));

    store(&path, 111, &solid_png(20, 10));
    assert_eq!(stored_dimensions(&bucket, &path), Some((256, 128)));
    assert!(lookup(&path, 111).is_some());
}

#[test]
fn stale_entries_are_misses() {
    let (_guard, _bucket) = BucketGuard::unique("stale");
    let source = unique_source("stale");
    let path = source.join("photo.jpg");
    std::fs::write(&path, b"source").expect("the fixture should be written");
    store(&path, 111, &solid_png(64, 64));
    assert!(lookup(&path, 111).is_some());
    assert_eq!(lookup(&path, 222), None);

    let other = source.join("other.jpg");
    std::fs::write(&other, b"source").expect("the fixture should be written");
    let (_, name) = cache_key(&other).expect("the other path should key");
    let dir = shared_cache_dir().expect("the cache dir should resolve");
    let ours = {
        let (_, name) = cache_key(&path).expect("the path should key");
        std::fs::read(dir.join(name)).expect("our entry should exist")
    };
    std::fs::create_dir_all(&dir).expect("the cache dir should exist");
    std::fs::write(dir.join(name), ours).expect("the foreign copy should be written");
    assert_eq!(lookup(&other, 111), None);

    let raw = source.join("portrait.DNG");
    std::fs::write(&raw, b"source").expect("the fixture should be written");
    let (uri, name) = cache_key(&raw).expect("the RAW path should key");
    let untagged = normalize_to_canonical(&solid_png(64, 64), &uri, 111, false)
        .expect("the untagged entry should encode");
    std::fs::write(dir.join(name), untagged).expect("the untagged entry should be written");
    assert_eq!(lookup(&raw, 111), None);
    store(&raw, 111, &solid_png(64, 64));
    assert!(lookup(&raw, 111).is_some());

    // Strata named no `Software` while it cached JPEG and TIFF pictures as stored, not upright.
    for (name, software, hit) in [
        ("sideways.JPG", None, false),
        ("scan.tiff", None, false),
        ("drawing.png", None, true),
        ("theirs.jpg", Some("GNOME::ThumbnailFactory"), true),
    ] {
        let picture = source.join(name);
        std::fs::write(&picture, b"source").expect("the fixture should be written");
        let (uri, key) = cache_key(&picture).expect("the picture should key");
        let mut entry = with_text(&solid_png(64, 48), "Thumb::URI", &uri);
        entry = with_text(&entry, "Thumb::MTime", "111");
        if let Some(software) = software {
            entry = with_text(&entry, "Software", software);
        }
        std::fs::write(dir.join(key), entry).expect("the entry should be written");
        assert_eq!(lookup(&picture, 111).is_some(), hit, "{name}");
        store(&picture, 111, &solid_png(64, 48));
        let ours = lookup(&picture, 111).expect("a thumbnail Strata just stored should hit");
        assert_eq!(
            read_thumb_tags(&ours).and_then(|tags| tags.software),
            Some("Strata".to_owned()),
            "{name}"
        );
    }
}

#[test]
fn oversized_and_sparse_entries_are_misses_without_huge_reads() {
    let (_guard, bucket) = BucketGuard::unique("oversized");
    std::fs::create_dir_all(&bucket).expect("the bucket should exist");
    let source = unique_source("oversized");

    let path = source.join("huge.jpg");
    std::fs::write(&path, b"source").expect("the fixture should be written");
    let (_, name) = cache_key(&path).expect("the path should key");
    std::fs::write(bucket.join(&name), vec![0x41u8; 3 * 1024 * 1024])
        .expect("the oversized entry should be written");
    assert_eq!(lookup(&path, 111), None);

    let sparse = source.join("sparse.jpg");
    std::fs::write(&sparse, b"source").expect("the fixture should be written");
    let (_, sparse_name) = cache_key(&sparse).expect("the sparse path should key");
    let file =
        std::fs::File::create(bucket.join(&sparse_name)).expect("the sparse entry is created");
    file.set_len(100 * 1024 * 1024)
        .expect("the sparse entry should be sized");
    drop(file);
    assert_eq!(lookup(&sparse, 111), None);
}

#[test]
fn fifo_symlink_and_malformed_entries_are_safe_misses() {
    let (_guard, bucket) = BucketGuard::unique("hostile");
    std::fs::create_dir_all(&bucket).expect("the bucket should exist");
    let source = unique_source("hostile");

    let fifo_path = source.join("fifo.jpg");
    std::fs::write(&fifo_path, b"source").expect("the fixture should be written");
    let (_, fifo_name) = cache_key(&fifo_path).expect("the fifo path should key");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        bucket.join(&fifo_name),
        rustix::fs::Mode::from_bits_truncate(0o600),
    )
    .expect("the fifo should be created");
    assert_eq!(lookup(&fifo_path, 111), None);

    let canary = source.join("canary.txt");
    std::fs::write(&canary, b"canary").expect("the canary should be written");
    let link_path = source.join("linked.jpg");
    std::fs::write(&link_path, b"source").expect("the fixture should be written");
    let (_, link_name) = cache_key(&link_path).expect("the link path should key");
    symlink(&canary, bucket.join(&link_name)).expect("the symlink should be created");
    assert_eq!(lookup(&link_path, 111), None);
    assert_eq!(
        std::fs::read(&canary).expect("the canary should survive"),
        b"canary"
    );
    store(&link_path, 111, &solid_png(64, 64));
    assert_eq!(
        std::fs::read(&canary).expect("the canary should survive the store"),
        b"canary"
    );

    let bad_path = source.join("bad.jpg");
    std::fs::write(&bad_path, b"source").expect("the fixture should be written");
    let (_, bad_name) = cache_key(&bad_path).expect("the bad path should key");
    std::fs::write(bucket.join(&bad_name), b"definitely not a png")
        .expect("the garbage should be written");
    assert_eq!(lookup(&bad_path, 111), None);
    std::fs::write(bucket.join(&bad_name), b"\x89PNG\r\n\x1a\n\x00\x00")
        .expect("the truncation should be written");
    assert_eq!(lookup(&bad_path, 111), None);
    let mut extreme = b"\x89PNG\r\n\x1a\n".to_vec();
    extreme.extend_from_slice(&13u32.to_be_bytes());
    extreme.extend_from_slice(b"IHDR");
    extreme.extend_from_slice(&100_000u32.to_be_bytes());
    extreme.extend_from_slice(&100_000u32.to_be_bytes());
    extreme.extend_from_slice(&[8, 2, 0, 0, 0]);
    extreme.extend_from_slice(&[0, 0, 0, 0]);
    std::fs::write(bucket.join(&bad_name), &extreme).expect("the extreme entry is written");
    assert_eq!(lookup(&bad_path, 111), None);
}

#[test]
fn bucket_and_entries_keep_strict_modes_under_a_permissive_umask() {
    let (mut guard, bucket) = BucketGuard::unique("modes");
    guard.permissive_umask();
    let source = unique_source("modes");
    let path = source.join("photo.jpg");
    std::fs::write(&path, b"source").expect("the fixture should be written");
    store(&path, 111, &solid_png(64, 64));

    let dir_mode = std::fs::metadata(&bucket)
        .expect("the bucket should exist")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700);
    let (_, name) = cache_key(&path).expect("the path should key");
    let file_mode = std::fs::metadata(bucket.join(name))
        .expect("the entry should exist")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(file_mode, 0o600);
}

#[test]
fn uri_keys_cover_tricky_names() {
    let (_guard, _bucket) = BucketGuard::unique("urikeys");
    let source = unique_source("urikeys");
    let tricky = [
        "sp ace.jpg",
        "hash#tag.jpg",
        "what?.jpg",
        "at@home.jpg",
        "ünïcödé.jpg",
    ];
    for name in tricky {
        let path = source.join(name);
        std::fs::write(&path, b"source").expect("the fixture should be written");
        store(&path, 111, &solid_png(64, 64));
        assert!(
            lookup(&path, 111).is_some(),
            "name {name:?} should round-trip"
        );
        assert_eq!(lookup(&path, 222), None);
    }

    let raw_path = source.join(OsString::from_vec(b"raw-\xff.jpg".to_vec()));
    std::fs::write(&raw_path, b"source").expect("the raw fixture should be written");
    store(&raw_path, 111, &solid_png(64, 64));
    let hit = lookup(&raw_path, 111);
    assert!(hit.is_some() || cache_key(&raw_path).is_none());
}

fn bucket_entry_count(bucket: &Path) -> usize {
    std::fs::read_dir(bucket)
        .expect("the bucket should be listable")
        .count()
}

#[test]
fn files_inside_the_thumbnail_tree_are_never_cached() {
    let (_guard, bucket) = BucketGuard::unique("recursive");
    let root = bucket
        .parent()
        .expect("the bucket should sit under the thumbnails root");
    let source = unique_source("recursive");
    let photo = source.join("photo.jpg");
    std::fs::write(&photo, b"source").expect("the fixture should be written");
    store(&photo, 111, &solid_png(64, 64));
    let (_, entry_name) = cache_key(&photo).expect("the photo should key");
    let entry = bucket.join(entry_name);
    assert!(entry.is_file());
    assert_eq!(bucket_entry_count(&bucket), 1);

    let normal = root.join("normal").join("other.png");
    std::fs::create_dir_all(normal.parent().expect("the normal bucket has a parent"))
        .expect("the normal bucket should exist");
    std::fs::write(&normal, solid_png(32, 32)).expect("the sibling entry should be written");
    for inside in [entry.as_path(), normal.as_path()] {
        store(inside, 111, &solid_png(64, 64));
        assert_eq!(lookup(inside, 111), None, "{inside:?} must never hit");
    }
    assert_eq!(bucket_entry_count(&bucket), 1);

    let linked_root = source.join("linked-thumbnails");
    symlink(root, &linked_root).expect("the cache symlink should be created");
    let through_link = linked_root.join("large").join("via-link.png");
    std::fs::write(&through_link, solid_png(32, 32)).expect("the linked entry should be written");
    store(&through_link, 111, &solid_png(64, 64));
    assert_eq!(bucket_entry_count(&bucket), 2);
    std::fs::remove_file(&through_link).expect("the linked entry should be removed");

    let lookalike = source.join("thumbnails-old").join("photo.png");
    std::fs::create_dir_all(lookalike.parent().expect("the lookalike has a parent"))
        .expect("the lookalike dir should exist");
    std::fs::write(&lookalike, b"source").expect("the lookalike should be written");
    store(&lookalike, 111, &solid_png(64, 64));
    assert!(lookup(&lookalike, 111).is_some());
    assert_eq!(bucket_entry_count(&bucket), 2);
}

#[test]
fn normalizer_rejects_degenerate_renders() {
    let (_guard, bucket) = BucketGuard::unique("reject");
    let source = unique_source("reject");
    let path = source.join("photo.jpg");
    std::fs::write(&path, b"source").expect("the fixture should be written");

    let mut jpeg = Vec::new();
    image::RgbImage::from_pixel(64, 64, image::Rgb([10, 20, 30]))
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg),
            image::ImageFormat::Jpeg,
        )
        .expect("a test JPEG should encode");

    let mut truncated_idat = png_ihdr_stub(64, 64);
    truncated_idat.extend_from_slice(&16u32.to_be_bytes());
    truncated_idat.extend_from_slice(b"IDAT");
    truncated_idat.extend_from_slice(&[0x78, 0x9c, 0x01, 0x02]);

    let invalid_inputs: &[(&str, Vec<u8>)] = &[
        ("empty", Vec::new()),
        ("garbage", b"not a png".to_vec()),
        ("valid jpeg (no sniffing)", jpeg),
        (
            "svg",
            b"<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'/>".to_vec(),
        ),
        ("zero width", png_ihdr_stub(0, 64)),
        ("oversized edge", png_ihdr_stub(4097, 16)),
        ("oversized pixel count", png_ihdr_stub(4096, 4096)),
        ("decompression bomb header", png_ihdr_stub(100_000, 100_000)),
        ("truncated IDAT", truncated_idat),
    ];
    for (label, bytes) in invalid_inputs {
        assert!(
            normalize_to_canonical(bytes, "file:///x.jpg", 1, false).is_err(),
            "normalizer must reject {label}"
        );
        store(&path, 1, bytes);
    }
    assert_eq!(lookup(&path, 1), None);
    assert!(
        !bucket.exists() || bucket_entry_count(&bucket) == 0,
        "rejected renders must not leave cache files"
    );
    assert!(ensure_cache_dir(&PathBuf::from("/proc/strata-nope/thumbnails")).is_err());
}

#[test]
fn canonical_encoding_preserves_alpha_and_strips_foreign_chunks() {
    let (_guard, _bucket) = BucketGuard::unique("alpha");
    let source = unique_source("alpha");
    let rgba_path = source.join("transparent.png");
    let rgb_path = source.join("opaque.png");
    std::fs::write(&rgba_path, b"source").expect("the rgba fixture should be written");
    std::fs::write(&rgb_path, b"source").expect("the rgb fixture should be written");

    store(
        &rgba_path,
        42,
        &solid_rgba_png(320, 160, [40, 120, 200, 96]),
    );
    let cached_rgba = lookup(&rgba_path, 42).expect("transparent thumbnail should hit");
    let decoded_rgba = image::load_from_memory_with_format(&cached_rgba, image::ImageFormat::Png)
        .expect("cached RGBA PNG should decode");
    assert_eq!((decoded_rgba.width(), decoded_rgba.height()), (256, 128));
    assert!(decoded_rgba.color().has_alpha());
    let sample = decoded_rgba.to_rgba8().get_pixel(128, 64).0;
    assert_eq!(sample[3], 96);

    store(&rgb_path, 42, &solid_png(320, 160));
    let cached_rgb = lookup(&rgb_path, 42).expect("opaque thumbnail should hit");
    let decoded_rgb = image::load_from_memory_with_format(&cached_rgb, image::ImageFormat::Png)
        .expect("cached RGB PNG should decode");
    assert_eq!((decoded_rgb.width(), decoded_rgb.height()), (256, 128));
    assert!(!decoded_rgb.color().has_alpha());

    // Already-canonical 256 px image skips scaling while keeping alpha and rewriting tags cleanly.
    let mut with_exif = solid_rgba_png(256, 192, [10, 20, 30, 128]);
    let iend_offset = with_exif.len() - 12;
    let exif_payload = b"Exif\0\0MM\x00\x2a";
    let mut exif_chunk = Vec::new();
    exif_chunk.extend_from_slice(&(exif_payload.len() as u32).to_be_bytes());
    exif_chunk.extend_from_slice(b"eXIf");
    exif_chunk.extend_from_slice(exif_payload);
    let mut crc = flate2::Crc::new();
    crc.update(b"eXIf");
    crc.update(exif_payload);
    exif_chunk.extend_from_slice(&crc.sum().to_be_bytes());
    with_exif.splice(iend_offset..iend_offset, exif_chunk);
    assert!(png_contains_chunk(&with_exif, b"eXIf"));

    let normalized_raw = normalize_to_canonical(&with_exif, "file:///photo.dng", 77, true)
        .expect("canonical RGBA with eXIf should normalize");
    assert_eq!(png_dimensions(&normalized_raw), Some((256, 192)));
    assert!(!png_contains_chunk(&normalized_raw, b"eXIf"));
    let tags = read_thumb_tags(&normalized_raw).expect("normalized PNG must carry Thumb tags");
    assert_eq!(tags.uri, "file:///photo.dng");
    assert_eq!(tags.mtime, "77");
    assert_eq!(tags.raw_render.as_deref(), Some("1"));

    let normalized_plain = normalize_to_canonical(&with_exif, "file:///photo.png", 77, false)
        .expect("non-raw PNG should normalize");
    let plain_tags = read_thumb_tags(&normalized_plain).expect("non-raw PNG must carry Thumb tags");
    assert_eq!(plain_tags.raw_render, None);
}

fn volume_bucket(volume: &Path) -> PathBuf {
    volume
        .join(format!(".strata-{}", rustix::process::geteuid().as_raw()))
        .join("thumbnails")
        .join("large")
}

fn files_in(directory: &Path) -> usize {
    std::fs::read_dir(directory).map_or(0, Iterator::count)
}

#[test]
fn a_private_volumes_thumbnails_stay_on_the_volume() {
    let (_guard, shared) = BucketGuard::unique("private-volume");
    let volume = tempfile::tempdir().expect("volume");
    let _declared = private_volumes::declare_for_test(volume.path());
    let picture = volume.path().join("picture.png");
    std::fs::write(&picture, b"source").expect("source");
    let (_, name) = cache_key(&picture).expect("key");

    store(&picture, 7, &solid_png(64, 32));
    let kept = volume_bucket(volume.path());
    assert!(kept.join(&name).is_file() && files_in(&shared) == 0);
    assert_eq!(
        lookup(&picture, 7).as_deref().and_then(png_dimensions),
        Some((256, 128))
    );

    let ordinary = unique_source("private-volume-link");
    let linked = ordinary.join("shortcut").join("picture.png");
    symlink(volume.path(), ordinary.join("shortcut")).expect("link");
    store(&linked, 7, &solid_png(64, 32));
    assert!(lookup(&linked, 7).is_some());
    assert!(files_in(&kept) == 2 && files_in(&shared) == 0);
}

#[test]
fn a_volume_that_cannot_be_written_never_falls_back_to_the_shared_cache() {
    let (_guard, shared) = BucketGuard::unique("private-volume-read-only");
    let volume = tempfile::tempdir().expect("volume");
    let _declared = private_volumes::declare_for_test(volume.path());
    let picture = volume.path().join("picture.png");
    std::fs::write(&picture, b"source").expect("source");
    std::fs::set_permissions(volume.path(), std::fs::Permissions::from_mode(0o555))
        .expect("read-only");

    store(&picture, 7, &solid_png(64, 32));
    let nowhere = lookup(&picture, 7).is_none() && files_in(&shared) == 0;
    std::fs::set_permissions(volume.path(), std::fs::Permissions::from_mode(0o755))
        .expect("writable");
    assert!(nowhere && !volume_bucket(volume.path()).exists());
}

#[test]
fn removal_takes_only_the_private_volumes_thumbnails_out_of_the_shared_cache() {
    let (_guard, shared) = BucketGuard::unique("private-volume-removal");
    let volume = tempfile::tempdir().expect("volume");
    let ordinary = unique_source("private-volume-removal");
    let (secret, plain) = (volume.path().join("secret.png"), ordinary.join("plain.png"));
    // Cached before the volume counted as private, as an earlier version did.
    store(&secret, 7, &solid_png(64, 32));
    store(&plain, 7, &solid_png(64, 32));
    // Another program's failure entry, two folders down.
    let failed = shared
        .parent()
        .expect("tree")
        .join("fail")
        .join("other-app");
    std::fs::create_dir_all(&failed).expect("fail folder");
    let (_, name) = cache_key(&secret).expect("key");
    std::fs::copy(shared.join(&name), failed.join(&name)).expect("failure entry");
    assert_eq!(remove_private_volume_thumbnails(), 0, "no such volume yet");

    let _declared = private_volumes::declare_for_test(volume.path());
    assert_eq!(remove_private_volume_thumbnails(), 2);
    assert!(!shared.join(&name).exists() && !failed.join(&name).exists());
    assert!(lookup(&plain, 7).is_some());
}

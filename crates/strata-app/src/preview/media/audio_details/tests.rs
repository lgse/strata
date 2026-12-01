// SPDX-License-Identifier: MIT

use std::io::Cursor;

use image::{ImageFormat, Rgba, RgbaImage};
use strata_core::file_activity;

use super::*;

static LOCK: Mutex<()> = Mutex::new(());

fn png(r: u8, w: u32, h: u32) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    RgbaImage::from_pixel(w, h, Rgba([r, 40, 80, 255]))
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

#[test]
fn folder_and_embedded_cover_precedence_cache_invalidation_and_fencing() {
    let _g = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clear_cache();
    let dir = tempfile::tempdir().unwrap();
    let job = Cancellation::default();
    let decodes = Cell::new(0);
    let parse = |p: &Path, op: ParseOperation, _: &Cancellation| {
        assert_eq!(op, ParseOperation::PreviewImage);
        decodes.set(decodes.get() + 1);
        std::fs::read(p).ok()
    };
    let load = || load_folder_art(dir.path(), &job, &job, &parse).unwrap();

    assert!(load().is_none());
    let folder_png = dir.path().join("folder.png");
    std::fs::write(&folder_png, png(10, 2, 2)).unwrap();
    let first = load().unwrap();
    assert_eq!(
        (decodes.get(), load().unwrap().id, first.id),
        (1, first.id, decode_cover(&png(10, 2, 2)).unwrap().id)
    );

    // Higher-ranked cover.jpg wins; fenced folder returns None; rename invalidates cache.
    let cover_jpg = dir.path().join("cover.jpg");
    std::fs::write(&cover_jpg, png(120, 2, 2)).unwrap();
    let higher = load().unwrap();
    assert!(decodes.get() == 2 && first.id != higher.id);

    let fence = file_activity::begin(file_activity::OperationScope::default())
        .fence([dir.path().to_owned()]);
    assert!(load_folder_art(dir.path(), &job, &job, &parse).is_none());
    drop(fence);

    let tmp = dir.path().join("rep.tmp");
    std::fs::write(&tmp, png(220, 2, 2)).unwrap();
    std::fs::rename(&tmp, &cover_jpg).unwrap();
    let replaced = load().unwrap();
    assert!(decodes.get() == 3 && higher.id != replaced.id);

    // Embedded cover beats folder art; JSON `null` falls back to folder art.
    let song = dir.path().join("track.mp3");
    std::fs::write(&song, b"audio").unwrap();
    let emb = png(200, 2, 2);
    for (reply, exp_id) in [
        (emb.clone(), content_id(&emb)),
        (b"null".to_vec(), replaced.id),
    ] {
        let (cover, ok) = probe_cover(&song, Some(dir.path()), &job, &job, &|p, op, _| match op {
            ParseOperation::AudioCover => Some(reply.clone()),
            ParseOperation::PreviewImage => std::fs::read(p).ok(),
            _ => None,
        });
        assert!(ok && cover.unwrap().id == exp_id);
    }

    std::fs::remove_file(&cover_jpg).unwrap();
    std::fs::remove_file(&folder_png).unwrap();
    assert!(load().is_none());
}

#[test]
fn cover_resize_cap_and_lru_byte_budget_clear() {
    let _g = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dec = decode_cover(&png(50, 2048, 1536)).unwrap();
    assert_eq!((dec.size, dec.rgba.len()), ([1024, 768], 1024 * 768 * 4));

    clear_caches();
    let mut cache: Lru<u32, u32> = Lru::with_byte_limit(12, 100);
    cache.insert_sized(1, 10, 60);
    cache.insert_sized(2, 20, 60);
    assert_eq!(
        (cache.get(&1), cache.get(&2), cache.byte_count()),
        (None, Some(20), 60)
    );
    cache.insert_sized(3, 30, 200);
    assert_eq!(
        (cache.get(&3), cache.get(&2), cache.byte_count()),
        (None, Some(20), 60)
    );

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cover.png"), png(90, 2, 2)).unwrap();
    assert!(
        load_folder_art(
            dir.path(),
            &Cancellation::default(),
            &Cancellation::default(),
            &|p, _, _| std::fs::read(p).ok()
        )
        .unwrap()
        .is_some()
    );
    assert!(folder_cache().lock().unwrap().byte_count() > 0);
    clear_caches();
    assert_eq!(folder_cache().lock().unwrap().byte_count(), 0);
}

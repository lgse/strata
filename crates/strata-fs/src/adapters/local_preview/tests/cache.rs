// SPDX-License-Identifier: MIT

use super::*;

fn cache_key(path: &str, modified: i64) -> PreviewCacheKey {
    PreviewCacheKey {
        path: PathBuf::from(path),
        modified,
        pdf_page: None,
        model: None,
        route: None,
    }
}

fn pdf_key(page: i32, size: PdfRenderSize) -> PreviewCacheKey {
    PreviewCacheKey {
        pdf_page: Some((page, size)),
        ..cache_key("doc.pdf", 300)
    }
}

fn pdf_page(png: Vec<u8>, page: i32, pages: i32) -> PreviewContent {
    PreviewContent::Pdf {
        png,
        page,
        pages,
        text_layer: None,
    }
}

fn raster(png: Vec<u8>) -> PreviewContent {
    PreviewContent::Rasterized {
        png,
        source_size: None,
    }
}

fn load_page(
    provider: &LocalPreviewProvider,
    context: &glib::MainContext,
    request: &PreviewRequest,
    png: &[u8],
    cached: bool,
) -> Vec<PreviewEvent> {
    let rendered = png.to_vec();
    load_until_first_event(provider, context, request.clone(), move |_, _, _, _, _| {
        assert!(!cached, "expected cache hit");
        Ok(parse_output(rendered, 0, 40))
    })
}

#[test]
fn previews_of_a_private_volumes_files_leave_the_cache_when_it_locks() {
    let volume = tempfile::tempdir().expect("volume");
    let secret = volume.path().join("secret.png");
    let (kept, forgotten) = (
        cache_key("/elsewhere/plain.png", 1),
        cache_key(secret.to_str().expect("utf-8"), 1),
    );
    let cached = |key: &PreviewCacheKey| PREVIEW_CACHE.with(|cache| cache.borrow_mut().get(key));
    let unlocked = private_volumes::declare_for_test(volume.path());
    forget_gone_volumes();
    for key in [&kept, &forgotten] {
        PREVIEW_CACHE.with(|cache| cache.borrow_mut().insert(key.clone(), raster(vec![1, 2])));
    }

    drop(unlocked);
    forget_gone_volumes();
    assert!(cached(&kept).is_some() && cached(&forgotten).is_none());
}

#[test]
fn preview_cache_stores_evicts_lru_replaces_and_accounts_bytes() {
    let mut cache = PreviewCache {
        entries: HashMap::new(),
        recent: VecDeque::new(),
        byte_count: 0,
    };

    let img = PreviewContent::Rasterized {
        png: vec![1, 2, 3, 4],
        source_size: Some((2400, 200)),
    };
    cache.insert(cache_key("test1.png", 100), img.clone());
    cache.insert(
        cache_key("test2.txt", 200),
        PreviewContent::Text {
            content: "hello world".into(),
            truncated: false,
        },
    );
    assert_eq!(cache.get(&cache_key("test1.png", 100)), Some(img));
    assert_eq!(cache.byte_count, 15);

    let vp = PdfRenderSize::new(640, 800);
    cache.insert(pdf_key(0, vp), pdf_page(vec![10, 20], 0, 2));
    cache.insert(pdf_key(1, vp), pdf_page(vec![30, 40, 50], 1, 2));
    assert_eq!(cache.get(&pdf_key(0, PdfRenderSize::new(800, 1_800))), None);

    cache.insert(
        cache_key("clip.mp4", 1),
        PreviewContent::SandboxedMedia {
            media: SandboxedMedia {
                path: "clip.mp4".into(),
                size: MediaPreviewSize::new(520, 800),
                backend: MediaPreviewBackend::Software,
                input_owner: None,
                audio_only: false,
                known_audio_duration_us: None,
            },
        },
    );
    assert_eq!(cache.get(&cache_key("clip.mp4", 1)), None);

    cache.insert(cache_key("test1.png", 100), raster(vec![0; 3]));
    assert_eq!(cache.byte_count, 19);
    cache.evict_path(Path::new("doc.pdf"));
    assert!(cache.entries.len() == 2 && cache.recent.len() == 2 && cache.byte_count == 14);
    cache.clear();
    assert!(cache.entries.is_empty() && cache.recent.is_empty() && cache.byte_count == 0);

    // LRU eviction preserves touched oldest key and evicts untouched next key.
    let keys: Vec<_> = (0..=MAX_PREVIEW_CACHE_ENTRIES)
        .map(|i| cache_key(&format!("img-{i}.png"), i as i64))
        .collect();
    for k in &keys[..MAX_PREVIEW_CACHE_ENTRIES] {
        cache.insert(k.clone(), raster(vec![0]));
    }
    assert!(cache.get(&keys[0]).is_some());
    cache.insert(keys[MAX_PREVIEW_CACHE_ENTRIES].clone(), raster(vec![0]));
    assert!(
        cache.get(&keys[0]).is_some()
            && cache.get(&keys[1]).is_none()
            && cache.byte_count == MAX_PREVIEW_CACHE_ENTRIES
    );
}

#[test]
fn pdf_pages_beyond_first_skip_cache_and_evict_clears_first_page() {
    with_default_main_context(|provider, context| {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("book.pdf");
        fs::write(&path, b"%PDF-1.4\n").expect("pdf");
        provider.evict(&path);

        let mut req = preview_request(crate::model::Location::local(&path), "book.pdf");
        req.entry.modified_unix_seconds = crate::model::MetadataValue::Known(42);
        req.pdf_page = 1;
        let renders = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..2 {
            let count = renders.clone();
            let events =
                load_until_first_event(provider, context, req.clone(), move |_, _, page, _, _| {
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Ok(parse_output(vec![7; 32], page, 10))
                });
            assert!(matches!(events.first(), Some(PreviewEvent::Ready(_))));
        }
        assert_eq!(renders.load(std::sync::atomic::Ordering::Relaxed), 2);

        req.pdf_page = 0;
        let _ = load_page(provider, context, &req, &[9; 16], false);
        let _ = load_page(provider, context, &req, &[9; 16], true);
        provider.evict(&path);
        let _ = load_page(provider, context, &req, &[9; 16], false);
        provider.evict(&path);
    });
}

#[test]
fn zoomed_image_renders_ask_for_their_edge_and_bypass_the_preview_cache() {
    with_default_main_context(|provider, context| {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("photo.png");
        fs::write(&path, b"\x89PNG\r\n\x1a\n").expect("png");
        provider.evict(&path);

        let mut req = preview_request(crate::model::Location::local(&path), "photo.png");
        req.entry.modified_unix_seconds = crate::model::MetadataValue::Known(42);
        let edge = crate::sandbox::ImageRenderEdge::new(1600);
        let zoomed = PreviewRequest {
            image_edge: Some(edge),
            ..req.clone()
        };
        let shown = |events: &[PreviewEvent]| match events {
            [PreviewEvent::Ready(p)] => match &p.content {
                PreviewContent::Rasterized { png, .. } => png.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        for _ in 0..2 {
            let events =
                load_until_first_event(provider, context, zoomed.clone(), move |_, op, _, _, _| {
                    assert_eq!(op, ParseOperation::PreviewImageAt(edge));
                    Ok(parse_output(vec![7; 32], 0, 0))
                });
            assert_eq!(shown(&events), vec![7; 32]);
        }

        for cached in [false, true] {
            let events = load_page(provider, context, &req, &[9; 16], cached);
            assert_eq!(shown(&events), vec![9; 16]);
        }
        provider.evict(&path);
    });
}

#[test]
fn cold_previews_with_shared_thumbnails_match_rendered_cache_hits() {
    crate::test_support::isolated_test(
        "adapters::local_preview::tests::cache::cold_previews_with_shared_thumbnails_match_rendered_cache_hits",
        || {
            let dir = tempfile::tempdir().expect("dir");
            for name in ["document.pdf", "image.png"] {
                let path = dir.path().join(name);
                let _setup =
                    crate::util::ui_thread::allow(crate::util::ui_thread::Exception::TestSetup);
                let surface =
                    cairo::ImageSurface::create(cairo::Format::ARgb32, 640, 800).expect("surface");
                let mut png = Vec::new();
                surface.write_to_png(&mut png).expect("png");
                crate::adapters::thumbnail_cache::store(&path, 1, &png);
                assert_ne!(
                    crate::adapters::thumbnail_cache::lookup(&path, 1).expect("thumb"),
                    png
                );

                let mut req = preview_request(crate::model::Location::local(&path), name);
                req.entry.modified_unix_seconds = crate::model::MetadataValue::Known(1);
                let provider = software_provider();
                let context = glib::MainContext::default();
                let _owner = context.acquire().expect("owner");
                let expected = if name.ends_with(".pdf") {
                    pdf_page(png.clone(), 0, 40)
                } else {
                    raster(png.clone())
                };
                for cached in [false, true] {
                    let events = load_page(&provider, &context, &req, &png, cached);
                    assert!(
                        matches!(events.as_slice(), [PreviewEvent::Ready(p)] if p.content == expected)
                    );
                }
            }
        },
    );
}

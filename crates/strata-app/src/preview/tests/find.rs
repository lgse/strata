// SPDX-License-Identifier: MIT

use rune::{Key, Mods, clipboard::MemoryClipboard};
use strata_components::preview_drawer::{FindStatus, HostedPreview};
use strata_core::model::Location;

use super::{
    super::{document, viewer::Viewer},
    MODULE, focus_view, focused_key, press, select,
};
use crate::{
    host::offscreen::Offscreen,
    test_support::{PATIENCE, fixture, hosted},
};

fn open_markdown(host: &mut Offscreen, name: &str, body: &str) -> tempfile::TempDir {
    let folder = fixture();
    std::fs::write(folder.path().join(name), body).expect("write markdown fixture");
    host.app().open(Location::local(folder.path()));
    let counted = |host: &Offscreen| host.app().browser().column_entry_counts(0).is_some();
    assert!(host.run_until(PATIENCE, counted), "listing loads");
    while host.turn() {}
    select(host, &Location::local(folder.path().join(name)));
    let loaded = host.run_until(PATIENCE, |host| {
        matches!(
            &host.app().preview.viewer,
            Viewer::Document(doc) if doc.is_rendered_document_for_test()
        )
    });
    assert!(loaded, "rendered document preview loads");
    while host.turn() {}
    folder
}

fn type_text(host: &mut Offscreen, text: &str) {
    for ch in text.chars() {
        press(host, Key::Text(ch.to_string()), Mods::default());
    }
}

fn clipboard_text(mem: &MemoryClipboard) -> Option<String> {
    mem.text().as_deref().cloned()
}

#[test]
fn rendered_document_find_across_2kib_split_keeps_full_selection_on_escape_and_copy() {
    hosted(
        MODULE,
        "find::rendered_document_find_across_2kib_split_keeps_full_selection_on_escape_and_copy",
        |mut host| {
            let mem = rune::clipboard::memory();
            host.runtime().use_clipboard(&mem);

            // Place the target phrase across the 2 KiB chunk split of a > 4 KiB paragraph,
            // plus a second single-unit occurrence in a short following paragraph.
            let phrase = "CROSS CHUNK TARGET PHRASE";
            let long_paragraph = format!(
                "{}{phrase}! {}",
                "word ".repeat(408), // 2040 bytes: lands inside `phrase` at the 2048 B split
                "tail ".repeat(520), // > 4 KiB total so chunk 0 splits at 2048 B
            );
            let markdown = format!("{long_paragraph}\n\nLater paragraph with {phrase} intact.\n");
            let _folder = open_markdown(&mut host, "split.md", &markdown);

            let unit_count = host
                .app()
                .preview
                .viewer
                .document_state()
                .expect("rendered document state")
                .document()
                .units
                .len();
            assert!(
                unit_count >= 3,
                "long paragraph should split into multiple virtual units, got {unit_count}"
            );

            focus_view(&mut host);
            press(&mut host, Key::Right, Mods::default());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(document::DOCUMENT_KEY)
            );

            let ctrl = Mods {
                ctrl: true,
                ..Mods::default()
            };
            let shift = Mods {
                shift: true,
                ..Mods::default()
            };
            let cmd = Mods {
                cmd: true,
                ..Mods::default()
            };

            // Open Find with Ctrl+F and type the cross-chunk phrase.
            press(&mut host, Key::Text("f".into()), ctrl);
            assert!(host.app().preview.drawer.is_finding());
            type_text(&mut host, phrase);

            assert_eq!(
                host.app().preview.viewer.find_status(),
                Some(FindStatus {
                    current: Some(1),
                    total: 2,
                })
            );
            let first_match = host
                .app()
                .preview
                .viewer
                .document_state()
                .and_then(|d| d.current_match())
                .expect("current match 1");
            assert!(
                first_match.start.unit < first_match.end.unit,
                "match 1 must cross a real 2 KiB unit boundary: {first_match:?}"
            );

            // Step to match 2 (single unit) with Enter, then back to match 1 with Shift+Enter.
            press(&mut host, Key::Enter, Mods::default());
            assert_eq!(
                host.app().preview.viewer.find_status(),
                Some(FindStatus {
                    current: Some(2),
                    total: 2,
                })
            );
            let second_match = host
                .app()
                .preview
                .viewer
                .document_state()
                .and_then(|d| d.current_match())
                .expect("current match 2");
            assert_eq!(second_match.start.unit, second_match.end.unit);

            press(&mut host, Key::Enter, shift);
            assert_eq!(
                host.app().preview.viewer.find_status(),
                Some(FindStatus {
                    current: Some(1),
                    total: 2,
                })
            );

            // Close Find with Escape: focus returns to the document and full match stays selected.
            press(&mut host, Key::Escape, Mods::default());
            assert!(!host.app().preview.drawer.is_finding());
            assert_eq!(
                focused_key(&mut host).as_deref(),
                Some(document::DOCUMENT_KEY)
            );

            // Ctrl+C must copy the full cross-chunk phrase (not truncated at the first chunk).
            press(&mut host, Key::Command('c'), cmd);
            assert_eq!(clipboard_text(&mem).as_deref(), Some(phrase));

            // Shift+Right extends cleanly from the Find match's end across units.
            press(&mut host, Key::Right, shift);
            press(&mut host, Key::Command('c'), cmd);
            assert_eq!(
                clipboard_text(&mem).as_deref(),
                Some("CROSS CHUNK TARGET PHRASE!")
            );
        },
    );
}

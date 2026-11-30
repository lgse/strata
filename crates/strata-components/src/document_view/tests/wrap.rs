// SPDX-License-Identifier: MIT

use rune::{El, Env, Runtime, col, text};
use strata_kit::look::Look;

use super::*;

fn runtime_sized(units: Vec<Unit>, size: (f32, f32)) -> Runtime<Host> {
    let host = Host {
        doc: doc(units),
        look: Look::fallback(false),
        blocks: None,
        intents: Vec::new(),
    };
    let mut rt = Runtime::new(host, host_view, size, Env::new(false, 1.0));
    rt.frame(0.0);
    settle(&mut rt);
    rt
}

fn find_el(rt: &Runtime<Host>, row_leaf: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| is(&e.path, row_leaf))
        .unwrap_or_else(|| panic!("no element {row_leaf}"))
}

fn find_role_in_row(rt: &Runtime<Host>, row_key: &str, role: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.role == role && e.path.split('/').any(|seg| seg == row_key))
        .unwrap_or_else(|| panic!("no role {role:?} under {row_key}"))
}

#[test]
fn wrapped_code_block_and_prose_break_overlong_tokens_within_bounds() {
    let long_token = format!("fn {}() {{}}", "a".repeat(100));
    let long_url = format!("https://example.com/{}", "segment".repeat(18));
    let rt = runtime_sized(
        vec![
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                long_token,
            ),
            Unit::new(UnitKind::Paragraph, long_url),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: None,
                },
                "short",
            ),
            Unit::new(UnitKind::Paragraph, "short"),
        ],
        (350.0, 600.0),
    );

    let code_panel = find_role_in_row(&rt, "doc-u0", "code");
    let code_text = find_el(&rt, "doc-u0/t");
    let short_code_text = find_el(&rt, "doc-u2/t");

    assert!(
        code_panel.clips,
        "wrapped code panel must clip overflow as defense-in-depth"
    );
    let inner_left = code_panel.rect[0] + code_panel.inset[0];
    let inner_right = code_panel.rect[0] + code_panel.rect[2] - code_panel.inset[2];
    let inner_width = inner_right - inner_left;
    assert!(
        code_panel.rect[0] + code_panel.rect[2] <= 350.5,
        "code panel must stay inside viewport: rect={:?}",
        code_panel.rect
    );
    assert!(
        code_text.rect[0] >= inner_left - 0.5
            && code_text.rect[0] + code_text.rect[2] <= inner_right + 0.5,
        "code text rect {:?} must stay inside panel inner horizontal bounds [{inner_left}, {inner_right}]",
        code_text.rect
    );
    let [code_w, code_h] = code_text.text_size.expect("code text has laid-out size");
    let [_, single_code_h] = short_code_text
        .text_size
        .expect("short code text has laid-out size");
    assert!(
        code_w <= inner_width + 0.5,
        "laid-out code text width {code_w} must not exceed panel inner width {inner_width}"
    );
    assert!(
        code_h > single_code_h * 1.5,
        "100-char unbroken code token must wrap onto multiple lines (got {code_h} vs single-line {single_code_h})"
    );

    let para = find_role_in_row(&rt, "doc-u1", "paragraph");
    let prose_text = find_el(&rt, "doc-u1/t");
    let short_prose_text = find_el(&rt, "doc-u3/t");
    let [prose_w, prose_h] = prose_text.text_size.expect("prose text has laid-out size");
    let [_, single_prose_h] = short_prose_text
        .text_size
        .expect("short prose text has laid-out size");
    assert!(
        prose_text.rect[0] + prose_text.rect[2] <= para.rect[0] + para.rect[2] + 0.5,
        "prose text rect {:?} must stay inside paragraph rect {:?}",
        prose_text.rect,
        para.rect
    );
    assert!(
        prose_w <= para.rect[2] + 0.5,
        "laid-out prose URL width {prose_w} must not exceed paragraph width {}",
        para.rect[2]
    );
    assert!(
        prose_h > single_prose_h * 1.5,
        "long unbroken URL in prose must wrap onto multiple lines (got {prose_h} vs single-line {single_prose_h})"
    );
}

#[test]
fn wrapped_prose_still_breaks_at_word_boundaries_not_mid_word() {
    let prose = "hello world acknowledgements";
    let rt = runtime_sized(vec![Unit::new(UnitKind::Paragraph, prose)], (200.0, 400.0));

    let para = find_role_in_row(&rt, "doc-u0", "paragraph");
    let prose_text = find_el(&rt, "doc-u0/t");
    let doc_size = prose_text.text_size.expect("prose text has laid-out size");

    // Measure the same string with Rune's standard word-boundary `.wrap()` at the exact paragraph width.
    struct RefState {
        width: f32,
        prose: &'static str,
        font: rune::TextStyle,
    }
    fn ref_view(s: &RefState, _: &mut rune::Cx<RefState>) -> El {
        col()
            .w(s.width)
            .child(text(s.prose).key("ref").font(s.font).wrap().w_full())
    }
    let width = para.rect[2];
    let body_font = Look::fallback(false).kit.ty.body;
    let mut ref_rt = Runtime::new(
        RefState {
            width,
            prose,
            font: body_font,
        },
        ref_view,
        (width, 400.0),
        Env::new(false, 1.0),
    );
    ref_rt.frame(0.0);
    let ref_size = ref_rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("ref"))
        .expect("reference text")
        .text_size
        .expect("reference text size");

    assert!(
        (doc_size[0] - ref_size[0]).abs() <= 0.5 && (doc_size[1] - ref_size[1]).abs() <= 0.5,
        "normal multi-word prose must wrap at word boundaries identically to .wrap(): doc={doc_size:?}, ref={ref_size:?}"
    );
    assert!(
        doc_size[1] > body_font.line_px() * 1.5,
        "prose must wrap across multiple lines at viewport width 200 (got {doc_size:?})"
    );
    // "acknowledgements" fits on line 2 intact, so line 1 stops at the space rather than splitting mid-word.
    assert!(
        doc_size[0] < width - 15.0,
        "word-boundary wrap should leave trailing slack instead of splitting mid-word (width={width}, laid_out={})",
        doc_size[0]
    );
}

fn find_by_key(rt: &Runtime<Host>, key: &str) -> Option<rune::ElementInfo> {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
}

#[test]
fn unwrapped_document_left_aligns_all_rows_on_wide_viewport_instead_of_centering() {
    let mut rt = runtime_sized(
        vec![
            Unit::new(UnitKind::Heading(1), "Wide viewport heading"),
            Unit::new(UnitKind::Paragraph, "Prose paragraph on a wide drawer."),
            Unit::new(UnitKind::Quote, "Quoted line in a wide drawer."),
            Unit::new(UnitKind::ListItem { depth: 0 }, "• Listed entry"),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                "let left_aligned = true;",
            ),
            Unit::new(
                UnitKind::Table {
                    list_depth: None,
                    rows: vec![
                        vec![Cell::header("Col A"), Cell::header("Col B")],
                        vec![Cell::new("val 1"), Cell::new("val 2")],
                    ],
                },
                "",
            ),
        ],
        (1600.0, 700.0),
    );

    // With Word Wrap ON, rows center inside CONTENT_MAX_WIDTH (1280 px), offset by ~160 px.
    let wrapped_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    let wrapped_code_x = find_role_in_row(&rt, "doc-u4", "code").rect[0];
    assert!(
        wrapped_prose_x > 150.0 && wrapped_code_x > 150.0,
        "wrapped rows should center inside CONTENT_MAX_WIDTH on a 1600 px viewport (prose_x={wrapped_prose_x}, code_x={wrapped_code_x})"
    );
    assert!(
        find_by_key(&rt, "doc-sideways").is_none(),
        "wrapped document must not mount horizontal scrollbar"
    );

    // Toggle Word Wrap OFF: every row aligns cleanly to the left edge without 1280 px centering.
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    let unwrapped_heading_x = find_el(&rt, "doc-u0/t").rect[0];
    let unwrapped_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    let unwrapped_quote_x = find_role_in_row(&rt, "doc-u2", "blockquote").rect[0];
    let unwrapped_list_x = find_el(&rt, "doc-u3/t").rect[0];
    let unwrapped_code_panel = find_role_in_row(&rt, "doc-u4", "code");
    let unwrapped_table_x = find_by_key(&rt, "doc-u5-table")
        .expect("embedded table mounted")
        .rect[0];

    assert!(
        unwrapped_prose_x < wrapped_prose_x - 100.0,
        "unwrapped prose must shift to the left edge (wrapped={wrapped_prose_x}, unwrapped={unwrapped_prose_x})"
    );
    assert!(
        (unwrapped_heading_x - unwrapped_prose_x).abs() <= 0.5
            && (unwrapped_quote_x - unwrapped_prose_x).abs() <= 0.5
            && (unwrapped_code_panel.rect[0] - unwrapped_prose_x).abs() <= 0.5
            && (unwrapped_table_x - unwrapped_prose_x).abs() <= 0.5,
        "unwrapped heading, prose, quote, code panel, and table must share the left edge: \
         heading={unwrapped_heading_x}, prose={unwrapped_prose_x}, quote={unwrapped_quote_x}, \
         code={}, table={unwrapped_table_x}",
        unwrapped_code_panel.rect[0]
    );
    assert!(
        unwrapped_list_x > unwrapped_prose_x && unwrapped_list_x < wrapped_prose_x - 100.0,
        "unwrapped list item must keep its list indent relative to the left edge (list={unwrapped_list_x}, prose={unwrapped_prose_x})"
    );
    assert!(
        unwrapped_code_panel.rect[2] > crate::preview_drawer::CONTENT_MAX_WIDTH,
        "unwrapped code panel on a 1600 px viewport should not cap at CONTENT_MAX_WIDTH (got {})",
        unwrapped_code_panel.rect[2]
    );
    assert!(
        !rt.state.doc.sideways_bar().overflows(),
        "short unwrapped content on a 1600 px viewport must not overflow horizontally"
    );

    // Toggle Word Wrap back ON: rows re-center inside CONTENT_MAX_WIDTH.
    rt.update(|h, _| h.doc.set_wrap(Some(true)));
    settle(&mut rt);

    let rewrapped_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    assert!(
        (rewrapped_prose_x - wrapped_prose_x).abs() <= 0.5,
        "re-enabling wrap must restore centered alignment (before={wrapped_prose_x}, after={rewrapped_prose_x})"
    );
    assert!(
        find_by_key(&rt, "doc-sideways").is_none(),
        "re-enabling wrap must unmount horizontal scrollbar"
    );
}

#[test]
fn unwrapped_document_uses_single_shared_horizontal_scroll_across_prose_and_code() {
    let long_token = format!("fn {}() {{}}", "a".repeat(100));
    let long_url = format!("https://example.com/{}", "segment".repeat(18));
    let mut rt = runtime_sized(
        vec![
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                long_token,
            ),
            Unit::new(UnitKind::Paragraph, long_url),
            Unit::new(UnitKind::Quote, format!("Quote: {}", "word ".repeat(35))),
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: None,
                },
                "short",
            ),
            Unit::new(UnitKind::Paragraph, "short"),
        ],
        (400.0, 400.0),
    );

    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    // No per-row horizontal scroll containers on prose/code/quote rows.
    let per_row_x_scrollers: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| {
            !e.exiting
                && e.scroll_axes == [true, false]
                && e.path.split('/').any(|seg| seg.starts_with("doc-u"))
        })
        .collect();
    assert!(
        per_row_x_scrollers.is_empty(),
        "unwrapped prose/code rows must not create per-row horizontal scroll containers: {per_row_x_scrollers:?}"
    );

    // Single shared document viewport scrolls on both axes with a shared horizontal scrollbar.
    let scroll_vp = find_by_key(&rt, "doc-scroll").expect("document scroll viewport");
    assert_eq!(
        scroll_vp.scroll_axes,
        [true, true],
        "unwrapped document viewport must enable shared xy scrolling"
    );
    assert!(
        find_by_key(&rt, "doc-sideways").is_some(),
        "unwrapped document must mount shared horizontal scrollbar"
    );
    assert!(
        rt.state.doc.sideways_bar().overflows(),
        "wide unwrapped document must overflow horizontally on a 400 px viewport"
    );

    // Neither code nor prose wraps its long lines.
    let code_text = find_el(&rt, "doc-u0/t");
    let prose_text = find_el(&rt, "doc-u1/t");
    let quote_text = find_el(&rt, "doc-u2/t");
    let short_code_text = find_el(&rt, "doc-u3/t");
    let short_prose_text = find_el(&rt, "doc-u4/t");
    assert!(!code_text.wrap, "unwrapped code text must not wrap");
    assert!(!prose_text.wrap, "unwrapped prose text must not wrap");
    assert!(!quote_text.wrap, "unwrapped quote text must not wrap");

    let [code_w, code_h] = code_text.text_size.expect("unwrapped code text size");
    let [_, single_code_h] = short_code_text.text_size.expect("short code text size");
    assert!(
        code_w > scroll_vp.rect[2] + 50.0,
        "unwrapped 100-char code token must stay wider than the viewport ({code_w} vs {})",
        scroll_vp.rect[2]
    );
    assert!(
        (code_h - single_code_h).abs() <= 0.5,
        "unwrapped code token must stay single-line (got {code_h} vs {single_code_h})"
    );

    let [prose_w, prose_h] = prose_text.text_size.expect("unwrapped prose text size");
    let [_, single_prose_h] = short_prose_text.text_size.expect("short prose text size");
    assert!(
        prose_w > scroll_vp.rect[2] + 50.0,
        "unwrapped long prose URL must stay wider than the viewport ({prose_w} vs {})",
        scroll_vp.rect[2]
    );
    assert!(
        (prose_h - single_prose_h).abs() <= 0.5,
        "unwrapped prose URL must stay single-line (got {prose_h} vs {single_prose_h})"
    );

    // Code block copy button sits inside the expanded code panel without covering the code text.
    let code_panel = find_role_in_row(&rt, "doc-u0", "code");
    let copy_btn = find_by_key(&rt, "doc-u0-copy").expect("code copy button");
    assert!(
        code_panel.rect[2] >= code_w,
        "unwrapped code panel ({}) must expand to hold its unwrapped code ({code_w})",
        code_panel.rect[2]
    );
    assert!(
        copy_btn.rect[0] + copy_btn.rect[2] <= code_panel.rect[0] + code_panel.rect[2] + 0.5,
        "copy button {:?} must stay inside expanded code panel {:?}",
        copy_btn.rect,
        code_panel.rect
    );

    // Horizontal wheel scrolls code, prose, and quote rows together by the same horizontal delta.
    let before_code_x = code_text.rect[0];
    let before_prose_x = prose_text.rect[0];
    let before_quote_x = quote_text.rect[0];
    let wheel_at = (
        scroll_vp.rect[0] + scroll_vp.rect[2] / 2.0,
        scroll_vp.rect[1] + scroll_vp.rect[3] / 2.0,
    );
    rt.pointer_move(wheel_at.0, wheel_at.1);
    rt.wheel_xy(wheel_at.0, wheel_at.1, -150.0, 0.0);
    settle(&mut rt);

    let after_code_x = find_el(&rt, "doc-u0/t").rect[0];
    let after_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    let after_quote_x = find_el(&rt, "doc-u2/t").rect[0];
    let code_dx = before_code_x - after_code_x;
    let prose_dx = before_prose_x - after_prose_x;
    let quote_dx = before_quote_x - after_quote_x;

    assert!(
        code_dx > 10.0,
        "shared horizontal scroll must move rows left (code_dx={code_dx})"
    );
    assert!(
        (code_dx - prose_dx).abs() <= 0.5 && (code_dx - quote_dx).abs() <= 0.5,
        "all rows must scroll horizontally together by the same delta (code={code_dx}, prose={prose_dx}, quote={quote_dx})"
    );
    assert!(
        rt.state.doc.scroll_pos().offset[0] > 10.0,
        "document scroll_pos horizontal offset must advance: {:?}",
        rt.state.doc.scroll_pos()
    );

    // Dragging/clicking further right along the shared horizontal scrollbar advances all rows further together.
    let bar = find_by_key(&rt, "doc-sideways").expect("shared horizontal scrollbar");
    let before_bar_code_x = find_el(&rt, "doc-u0/t").rect[0];
    let before_bar_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    let track_x = bar.rect[0] + bar.rect[2] * 0.85;
    let track_y = bar.rect[1] + bar.rect[3] * 0.5;
    rt.pointer_move(track_x, track_y);
    rt.pointer_down(track_x, track_y);
    rt.pointer_up(track_x, track_y);
    settle(&mut rt);

    let after_bar_code_x = find_el(&rt, "doc-u0/t").rect[0];
    let after_bar_prose_x = find_el(&rt, "doc-u1/t").rect[0];
    let bar_code_dx = before_bar_code_x - after_bar_code_x;
    let bar_prose_dx = before_bar_prose_x - after_bar_prose_x;
    assert!(
        bar_code_dx > 20.0 && (bar_code_dx - bar_prose_dx).abs() <= 0.5,
        "shared horizontal scrollbar must move code and prose together (code_dx={bar_code_dx}, prose_dx={bar_prose_dx})"
    );
}

#[test]
fn toggling_wrap_on_off_on_resets_horizontal_offset_and_restores_wrapped_containment() {
    let long_token = format!("fn {}() {{}}", "z".repeat(100));
    let long_url = format!("https://example.com/{}", "segment".repeat(18));
    let mut rt = runtime_sized(
        vec![
            Unit::new(
                UnitKind::Code {
                    list_depth: None,
                    language: Some("rust".into()),
                },
                long_token,
            ),
            Unit::new(UnitKind::Paragraph, long_url),
        ],
        (350.0, 400.0),
    );

    // 1. Start wrapped: vertical-only scroll, code panel clips, long token wraps inside bounds.
    let initial_vp = find_by_key(&rt, "doc-scroll").expect("wrapped scroll viewport");
    assert_eq!(initial_vp.scroll_axes, [false, true]);
    let initial_code_x = find_el(&rt, "doc-u0/t").rect[0];
    let initial_code_h = find_el(&rt, "doc-u0/t")
        .text_size
        .expect("wrapped code size")[1];

    // 2. Toggle OFF and scroll horizontally right.
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    let vp = find_by_key(&rt, "doc-scroll").expect("unwrapped scroll viewport");
    assert_eq!(vp.scroll_axes, [true, true]);
    let mid = (vp.rect[0] + vp.rect[2] / 2.0, vp.rect[1] + vp.rect[3] / 2.0);
    rt.pointer_move(mid.0, mid.1);
    rt.wheel_xy(mid.0, mid.1, -180.0, 0.0);
    settle(&mut rt);
    assert!(
        rt.state.doc.scroll_pos().offset[0] > 20.0,
        "expected non-zero horizontal scroll offset while unwrapped"
    );

    // 3. Toggle back ON: vertical-only scroll, horizontal offset resets to 0.0, containment restored.
    rt.update(|h, _| h.doc.set_wrap(Some(true)));
    settle(&mut rt);

    let rewrapped_vp = find_by_key(&rt, "doc-scroll").expect("rewrapped scroll viewport");
    assert_eq!(
        rewrapped_vp.scroll_axes,
        [false, true],
        "toggling wrap back ON must restore vertical-only scrolling"
    );
    assert!(
        find_by_key(&rt, "doc-sideways").is_none(),
        "toggling wrap back ON must remove horizontal scrollbar"
    );
    assert_eq!(
        rt.state.doc.scroll_pos().offset[0],
        0.0,
        "toggling wrap back ON must reset horizontal scroll offset to 0.0"
    );

    let rewrapped_panel = find_role_in_row(&rt, "doc-u0", "code");
    let rewrapped_code = find_el(&rt, "doc-u0/t");
    assert!(
        rewrapped_panel.clips,
        "toggling wrap back ON must restore code panel overflow clipping"
    );
    assert!(
        (rewrapped_code.rect[0] - initial_code_x).abs() <= 0.5,
        "rewrapped code text must return to its unshifted left edge (initial={initial_code_x}, now={})",
        rewrapped_code.rect[0]
    );
    let [rewrapped_w, rewrapped_h] = rewrapped_code.text_size.expect("rewrapped code size");
    let inner_w = rewrapped_panel.rect[2] - rewrapped_panel.inset[0] - rewrapped_panel.inset[2];
    assert!(
        rewrapped_w <= inner_w + 0.5 && (rewrapped_h - initial_code_h).abs() <= 0.5,
        "rewrapped code must wrap back inside panel bounds (size=[{rewrapped_w}, {rewrapped_h}], inner_w={inner_w}, initial_h={initial_code_h})"
    );

    // 4. Toggle OFF a second time: starts cleanly at horizontal offset 0.0 (no stale offset leak).
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);
    assert_eq!(
        rt.state.doc.scroll_pos().offset[0],
        0.0,
        "re-entering unwrapped mode must start at horizontal offset 0.0"
    );
}

#[test]
fn unwrapped_document_measures_offscreen_wide_row_for_shared_scrollbar() {
    let mut units: Vec<Unit> = (0..40)
        .map(|i| Unit::new(UnitKind::Paragraph, format!("Short line {i}")))
        .collect();
    units.push(Unit::new(
        UnitKind::Code {
            list_depth: None,
            language: None,
        },
        format!("const FAR_WIDE_LINE: &str = \"{}\";", "w".repeat(120)),
    ));

    let mut rt = runtime_sized(units, (360.0, 260.0));
    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    assert!(
        rt.state.doc.sideways_bar().overflows(),
        "horizontal scrollbar must reflect wide off-screen virtualized rows before scrolling down"
    );
    assert!(
        rt.state.doc.scroll_pos().max[0] > 100.0,
        "shared horizontal scroll max must account for off-screen wide row: {:?}",
        rt.state.doc.scroll_pos()
    );
}

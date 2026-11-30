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

#[test]
fn unwrapped_mode_keeps_horizontal_scroll_without_breaking_long_tokens() {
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

    rt.update(|h, _| h.doc.set_wrap(Some(false)));
    settle(&mut rt);

    let code_wide = find_el(&rt, "doc-u0/wide");
    let code_text = find_el(&rt, "doc-u0/t");
    let short_code_text = find_el(&rt, "doc-u2/t");
    assert_eq!(
        code_wide.scroll_axes,
        [true, false],
        "unwrapped code block must expose horizontal scroll container"
    );
    assert!(!code_text.wrap, "unwrapped code text must not wrap");
    let [code_w, code_h] = code_text.text_size.expect("unwrapped code text size");
    let [_, single_code_h] = short_code_text.text_size.expect("short code text size");
    assert!(
        code_w > code_wide.rect[2] + 50.0,
        "unwrapped 100-char code token must stay wider than the viewport ({code_w} vs {})",
        code_wide.rect[2]
    );
    assert!(
        (code_h - single_code_h).abs() <= 0.5,
        "unwrapped code token must stay single-line (got {code_h} vs {single_code_h})"
    );
    let before_x = code_text.rect[0];
    let wheel_at = (
        code_wide.rect[0] + code_wide.rect[2] / 2.0,
        code_wide.rect[1] + code_wide.rect[3] / 2.0,
    );
    rt.pointer_move(wheel_at.0, wheel_at.1);
    rt.wheel_xy(wheel_at.0, wheel_at.1, -120.0, 0.0);
    settle(&mut rt);
    let after_x = find_el(&rt, "doc-u0/t").rect[0];
    assert!(
        after_x < before_x - 10.0,
        "unwrapped code block must scroll horizontally on wheel input (before={before_x}, after={after_x})"
    );

    let prose_wide = find_el(&rt, "doc-u1/wide");
    let prose_text = find_el(&rt, "doc-u1/t");
    let short_prose_text = find_el(&rt, "doc-u3/t");
    assert_eq!(
        prose_wide.scroll_axes,
        [true, false],
        "unwrapped prose must expose horizontal scroll container"
    );
    assert!(!prose_text.wrap, "unwrapped prose text must not wrap");
    let [prose_w, prose_h] = prose_text.text_size.expect("unwrapped prose text size");
    let [_, single_prose_h] = short_prose_text.text_size.expect("short prose text size");
    assert!(
        prose_w > prose_wide.rect[2] + 50.0,
        "unwrapped long prose URL must stay wider than the viewport ({prose_w} vs {})",
        prose_wide.rect[2]
    );
    assert!(
        (prose_h - single_prose_h).abs() <= 0.5,
        "unwrapped prose URL must stay single-line (got {prose_h} vs {single_prose_h})"
    );
}

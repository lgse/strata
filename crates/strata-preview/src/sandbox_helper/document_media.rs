// SPDX-License-Identifier: MIT

#[cfg(feature = "previews")]
use resvg::{tiny_skia, usvg, usvg::roxmltree};
use std::path::Path;
#[cfg(feature = "previews")]
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    os::unix::ffi::OsStringExt,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

pub(super) struct RenderedImage {
    pub png: Vec<u8>,
    pub source_size: Option<(i32, i32)>,
}

pub(super) fn image_with_size(path: &Path, edge: u32) -> Result<RenderedImage, String> {
    // Other loaders accept SVG dialects resvg rejects.
    #[cfg(feature = "previews")]
    if let Some(source) = super::svg_source(path)
        && let Ok(rendered) = svg(&source, edge)
    {
        let source_size = (rendered.width > 0 && rendered.height > 0)
            .then_some((rendered.width, rendered.height));
        return Ok(RenderedImage {
            png: rendered.png,
            source_size,
        });
    }
    let source_size = super::raster::image_dimensions(path);
    let png = super::raster::render_raster(path, edge as i32, source_size)?;
    Ok(RenderedImage { png, source_size })
}

pub(super) fn image(path: &Path, edge: u32) -> Result<Vec<u8>, String> {
    image_with_size(path, edge).map(|rendered| rendered.png)
}

#[cfg(feature = "previews")]
pub(super) fn mermaid(path: &Path) -> Result<Vec<u8>, String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    if source.len() > crate::services::document_media::DIAGRAM_INPUT_LIMIT
        || source.lines().count() > 256
    {
        return Err("Mermaid preview limit exceeded".into());
    }
    let source = mermaid_svg::render(&source).map_err(|error| error.to_string())?;
    if source.len() > 2 * 1024 * 1024 {
        return Err("Mermaid output limit exceeded".into());
    }
    svg(&source, 800).map(|rendered| rendered.png)
}

#[cfg(feature = "previews")]
const INVALID_EQUATION: &str = "Invalid or unsupported LaTeX equation";
/// RaTeX draws each glyph as its own outline, about 2.5 KiB apiece, so the largest equation the
/// input limit allows needs more room than a Mermaid diagram.
#[cfg(feature = "previews")]
const EQUATION_SVG_LIMIT: usize = 8 * 1024 * 1024;
/// Rules and box borders are 0.04 em thick; a `\colorbox` fill is at least 0.6 em each way.
#[cfg(feature = "previews")]
const FILL_MIN_EM: f64 = 0.2;

#[cfg(feature = "previews")]
pub(super) fn math(path: &Path, display: bool) -> Result<Vec<u8>, String> {
    let source = fs::read_to_string(path).map_err(|error| error.to_string())?;
    if source.len() > crate::services::document_media::MATH_INPUT_LIMIT {
        return Err("Equation input limit exceeded".into());
    }
    if source.chars().any(needs_shaping) {
        return Err(INVALID_EQUATION.into());
    }
    let nodes =
        ratex_parser::parse(&plain_tex(&source)).map_err(|_| INVALID_EQUATION.to_owned())?;
    let style = if display {
        ratex_types::math_style::MathStyle::Display
    } else {
        ratex_types::math_style::MathStyle::Text
    };
    let layout = ratex_layout::LayoutOptions {
        style,
        ..Default::default()
    };
    let tree = ratex_layout::layout(&nodes, &layout);
    // The parser bounds recursion and macro expansion; this bounds drawing work.
    ratex_layout::validate_layout(&tree).map_err(|_| INVALID_EQUATION.to_owned())?;
    let mut list = ratex_layout::to_display_list(&tree);
    drop_colour(&mut list);
    let options = ratex_svg::SvgOptions {
        // Points: 23 px per em, the size equations had before RaTeX.
        font_size: 17.25,
        padding: 0.0,
        embed_glyphs: true,
        ..Default::default()
    };
    let result = ratex_svg::render_to_svg(&list, &options);
    if result.len() > EQUATION_SVG_LIMIT {
        return Err("Equation output limit exceeded".into());
    }
    // Emoji become embedded PNG images, which `svg` drops; show the source instead.
    if result.contains("<image") {
        return Err(INVALID_EQUATION.into());
    }
    svg(&result, 800).map(|rendered| rendered.png)
}

/// Rewrites what a document preview has no use for and RaTeX would reject or draw: `\label`
/// (nothing here can refer to it), the equation numbers of the numbered environments (RaTeX
/// restarts them at 1 in every block), and `\mbox`, which it does not know.
#[cfg(feature = "previews")]
fn plain_tex(source: &str) -> String {
    let mut tex = String::with_capacity(source.len());
    let mut rest = source;
    while let Some(start) = rest.find(r"\label{") {
        let Some(len) = rest[start..].find('}') else {
            break;
        };
        tex.push_str(&rest[..start]);
        rest = &rest[start + len + 1..];
    }
    tex.push_str(rest);
    for name in ["equation", "align", "gather", "alignat"] {
        for edge in ["begin", "end"] {
            tex = tex.replace(
                &format!(r"\{edge}{{{name}}}"),
                &format!(r"\{edge}{{{name}*}}"),
            );
        }
    }
    tex.replace(r"\mbox{", r"\text{")
}

/// Scripts whose letters join or reorder. RaTeX places each character of `\text` on its own, so
/// these come out unshaped; the source reads better.
#[cfg(feature = "previews")]
fn needs_shaping(c: char) -> bool {
    matches!(
        c,
        // Hebrew and Arabic through the Indic scripts, Thai, Lao, Tibetan and Myanmar.
        '\u{0590}'..='\u{109F}'
        // Khmer and Mongolian.
        | '\u{1780}'..='\u{18AF}'
        // Hebrew and Arabic presentation forms.
        | '\u{FB1D}'..='\u{FDFF}'
        | '\u{FE70}'..='\u{FEFC}'
    )
}

/// The app tints an equation to the theme by brightness, so an author's colours would only make
/// parts of it faint. Draw everything in one colour and leave out coloured fills.
#[cfg(feature = "previews")]
fn drop_colour(list: &mut ratex_types::display_item::DisplayList) {
    use ratex_types::display_item::DisplayItem;
    list.items.retain(|item| {
        !matches!(item, DisplayItem::Rect { width, height, .. } if width.min(*height) > FILL_MIN_EM)
    });
    for item in &mut list.items {
        let (DisplayItem::GlyphPath { color, .. }
        | DisplayItem::Line { color, .. }
        | DisplayItem::Rect { color, .. }
        | DisplayItem::Path { color, .. }) = item;
        *color = ratex_types::color::Color::BLACK;
    }
}

#[cfg(feature = "previews")]
fn svg_options() -> usvg::Options<'static> {
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    }
}

#[cfg(feature = "previews")]
pub(super) fn svg_dimensions(source: &str) -> Option<(i32, i32)> {
    let tree = usvg::Tree::from_str(source, &svg_options()).ok()?;
    let size = tree.size();
    Some((size.width().round() as i32, size.height().round() as i32))
}

#[cfg(feature = "previews")]
pub(super) struct RenderedSvg {
    pub png: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

#[cfg(feature = "previews")]
pub(super) fn svg(source: &str, edge: u32) -> Result<RenderedSvg, String> {
    let mut options = svg_options();
    let tree = if source.contains("<text") {
        // Use the same XML parse for font hints and rendering so entity references agree.
        let xml = roxmltree::Document::parse_with_options(
            source,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .map_err(|error| error.to_string())?;
        load_text_fonts(&xml, &mut options);
        // Without fontconfig integration, fontdb's generic aliases can name missing
        // fonts. Resolve them to installed families before converting SVG text.
        let families: Vec<String> = options
            .fontdb
            .faces()
            .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
            .collect();
        let fallback = |preferred: &str| {
            families
                .iter()
                .find(|name| name.as_str() == preferred)
                .or_else(|| families.first())
                .cloned()
                .unwrap_or_else(|| preferred.to_owned())
        };
        let sans = fallback("DejaVu Sans");
        options.font_family = sans.clone();
        options.fontdb_mut().set_sans_serif_family(sans);
        options
            .fontdb_mut()
            .set_serif_family(fallback("DejaVu Serif"));
        options
            .fontdb_mut()
            .set_monospace_family(fallback("DejaVu Sans Mono"));
        usvg::Tree::from_xmltree(&xml, &options)
    } else {
        usvg::Tree::from_str(source, &options)
    }
    .map_err(|error| error.to_string())?;
    let size = tree.size();
    let edge = edge.clamp(1, crate::sandbox::ImageRenderEdge::MAX) as f32;
    let scale = (edge / size.width().max(size.height())).min(1.0);
    let width = (size.width() * scale).ceil().clamp(1.0, edge) as u32;
    let height = (size.height() * scale).ceil().clamp(1.0, edge) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height).ok_or("Cannot allocate image")?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().map_err(|error| error.to_string())?;
    Ok(RenderedSvg {
        png,
        width: size.width().round() as i32,
        height: size.height().round() as i32,
    })
}

#[cfg(feature = "previews")]
const FONT_FILE_LIMIT: usize = 32;
#[cfg(feature = "previews")]
const FONT_LIST_LIMIT: u64 = 4 * 1024 * 1024;
#[cfg(feature = "previews")]
const FONT_FAMILY_LIMIT: usize = 16;

#[cfg(feature = "previews")]
const GENERIC_FAMILIES: &[&[&str]] = &[
    &[
        "DejaVu Sans",
        "Liberation Sans",
        "Noto Sans",
        "FreeSans",
        "Arial",
    ],
    &[
        "DejaVu Serif",
        "Liberation Serif",
        "Noto Serif",
        "FreeSerif",
        "Times New Roman",
    ],
    &[
        "DejaVu Sans Mono",
        "Liberation Mono",
        "Noto Sans Mono",
        "FreeMono",
        "Courier New",
    ],
];

#[cfg(feature = "previews")]
fn load_text_fonts(xml: &roxmltree::Document<'_>, options: &mut usvg::Options) {
    if let Some(paths) = resolve_font_files(svg_font_families(xml)) {
        for path in paths {
            let _ = options.fontdb_mut().load_font_file(path);
        }
    }
    if options.fontdb.is_empty() {
        options.fontdb_mut().load_system_fonts();
        return;
    }

    options.font_resolver.select_fallback = glyph_fallback();
}

#[cfg(feature = "previews")]
fn glyph_fallback() -> usvg::FallbackSelectionFn<'static> {
    // Bound subprocesses per document, not per character in untrusted text.
    const MAX_MATCHES: usize = 4;
    let attempts = AtomicUsize::new(0);
    let select = usvg::FontResolver::default_fallback_selector();
    Box::new(move |c, used, db| {
        let matched = select(c, used, db);
        if matched.is_some() || attempts.load(Ordering::Relaxed) > MAX_MATCHES {
            return matched;
        }
        if attempts.fetch_add(1, Ordering::Relaxed) < MAX_MATCHES
            && let Some(path) = font_for_char(c)
            && Arc::make_mut(db).load_font_file(path).is_ok()
            && let Some(id) = select(c, used, db)
        {
            return Some(id);
        }
        attempts.store(MAX_MATCHES + 1, Ordering::Relaxed);
        Arc::make_mut(db).load_system_fonts();
        select(c, used, db)
    })
}

#[cfg(feature = "previews")]
fn font_for_char(c: char) -> Option<PathBuf> {
    let output = super::bounded_output(
        Command::new("fc-match").args(["--format", "%{file}", &format!(":charset={:x}", c as u32)]),
        4096,
    );
    super::process::successful_stdout(output).map(|bytes| OsString::from_vec(bytes).into())
}

#[cfg(feature = "previews")]
fn resolve_font_files(mut wanted: Vec<String>) -> Option<Vec<PathBuf>> {
    let output = super::bounded_output(
        Command::new("fc-list").args(["--format", "%{file}\t%{family}\n"]),
        FONT_LIST_LIMIT,
    )
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    let mut available: HashMap<String, PathBuf> = HashMap::new();
    for line in listing.lines() {
        let Some((file, families)) = line.split_once('\t') else {
            continue;
        };
        for family in families.split(',') {
            let family = family.trim().to_lowercase();
            if !family.is_empty() {
                available
                    .entry(family)
                    .or_insert_with(|| PathBuf::from(file));
            }
        }
    }
    if available.is_empty() {
        return None;
    }
    for slot in GENERIC_FAMILIES {
        if let Some(name) = slot
            .iter()
            .find(|name| available.contains_key(&name.to_lowercase()))
        {
            wanted.push((*name).to_owned());
        }
    }
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for name in wanted {
        if paths.len() >= FONT_FILE_LIMIT {
            break;
        }
        if let Some(path) = available.get(&name.to_lowercase())
            && seen.insert(path)
        {
            paths.push(path.clone());
        }
    }
    (!paths.is_empty()).then_some(paths)
}

#[cfg(feature = "previews")]
fn svg_font_families(xml: &roxmltree::Document<'_>) -> Vec<String> {
    let mut families = Vec::new();
    for node in xml.descendants().filter(|node| node.is_element()) {
        let css = if node.has_tag_name("style") {
            node.text()
        } else {
            node.attribute("style")
        };
        let styles = css
            .into_iter()
            .flat_map(|css| css.split(['{', '}', ';']))
            .filter_map(|rule| {
                let (key, value) = rule.split_once(':')?;
                key.trim()
                    .eq_ignore_ascii_case("font-family")
                    .then_some(value)
            });
        for value in node.attribute("font-family").into_iter().chain(styles) {
            for name in value.split(',') {
                let name = name.trim().trim_matches(['"', '\'']);
                if (1..=128).contains(&name.len()) {
                    families.push(name.to_owned());
                }
                if families.len() == FONT_FAMILY_LIMIT {
                    return families;
                }
            }
        }
    }
    families
}

#[cfg(all(test, feature = "previews"))]
mod tests;

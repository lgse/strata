// SPDX-License-Identifier: MIT

use std::{collections::HashMap, ffi::OsStr, fmt::Write as _, path::Path};

use docx_rs::{
    Bold, DocumentChild, Docx, Italic, Numberings, Paragraph, ParagraphChild, Run, RunChild,
    RunProperty, Table, TableCellContent, TableChild, TableRowChild, Underline,
};

use super::rich_text::{HTML_LIMIT, RichTextData, escape};

pub const DOCX_BYTE_LIMIT: u64 = 20 * 1024 * 1024;

mod namespaces;

pub fn is_document(content_type: &str, name: &OsStr) -> bool {
    content_type == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        || Path::new(name)
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|extension| extension.eq_ignore_ascii_case("docx"))
}

// Called only by the resource-limited sandbox helper: reading a Word file
// decompresses every part into memory before any output budget applies.
pub fn read_document(path: &Path) -> Result<RichTextData, String> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > DOCX_BYTE_LIMIT {
        return Err("Document is too large to preview safely".into());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let normalized = namespaces::normalize_package(&bytes)?;
    let docx = docx_rs::read_docx(&normalized).map_err(|e| e.to_string())?;
    Ok(to_html(&docx))
}

#[derive(Default)]
struct Body {
    html: String,
    lists: Vec<&'static str>,
    truncated: bool,
}

impl Body {
    fn paragraph(&mut self, paragraph: &Paragraph, numberings: &NumberingIndex) {
        let markup = inline_markup(&paragraph.children);
        if markup.trim().is_empty() {
            return;
        }
        if !self.fits(markup.len()) {
            return;
        }
        let property = &paragraph.property;
        if let Some(numbering) = &property.numbering_property {
            let level = numbering.level.as_ref().map_or(0, |level| level.val).min(8);
            let ordered = numbering
                .id
                .as_ref()
                .is_some_and(|id| numberings.is_ordered(id.id, level));
            self.open_lists(level + 1, ordered);
            let _ = write!(self.html, "<li>{markup}</li>");
        } else {
            self.close_lists();
            match property.style.as_ref().map(|style| style.val.as_str()) {
                Some(style) => match named_block(style) {
                    Block::Heading(level) => {
                        let _ = write!(self.html, "<h{level}>{markup}</h{level}>");
                    }
                    Block::Quote => {
                        let _ = write!(self.html, "<blockquote>{markup}</blockquote>");
                    }
                    Block::Paragraph => {
                        let _ = write!(self.html, "<p>{markup}</p>");
                    }
                },
                None => {
                    let _ = write!(self.html, "<p>{markup}</p>");
                }
            }
        }
    }

    fn fits(&mut self, addition: usize) -> bool {
        if self.html.len().saturating_add(addition) > HTML_LIMIT {
            self.truncated = true;
            return false;
        }
        true
    }

    fn table(&mut self, table: &Table) {
        self.close_lists();
        self.html.push_str("<table>");
        for (index, child) in table.rows.iter().enumerate() {
            let TableChild::TableRow(row) = child;
            let (open, close) = if index == 0 {
                ("<th>", "</th>")
            } else {
                ("<td>", "</td>")
            };
            let mut html = String::from("<tr>");
            for cell in &row.cells {
                let TableRowChild::TableCell(cell) = cell;
                html.push_str(open);
                let paragraphs = cell.children.iter().filter_map(|content| match content {
                    TableCellContent::Paragraph(paragraph) => {
                        Some(inline_markup(&paragraph.children))
                    }
                    _ => None,
                });
                let mut first = true;
                for markup in paragraphs.filter(|markup| !markup.trim().is_empty()) {
                    if !first {
                        html.push(' ');
                    }
                    first = false;
                    html.push_str(&markup);
                }
                html.push_str(close);
            }
            html.push_str("</tr>");
            if !self.fits(html.len()) {
                break;
            }
            self.html.push_str(&html);
        }
        self.html.push_str("</table>");
    }

    fn open_lists(&mut self, depth: usize, ordered: bool) {
        let tag = if ordered { "ol" } else { "ul" };
        while self.lists.len() > depth
            || (depth > 0 && self.lists.len() == depth && self.lists[depth - 1] != tag)
        {
            let open = self.lists.pop().expect("open list");
            let _ = write!(self.html, "</{open}>");
        }
        while self.lists.len() < depth {
            let _ = write!(self.html, "<{tag}>");
            self.lists.push(tag);
        }
    }

    fn close_lists(&mut self) {
        self.open_lists(0, false);
    }

    fn finish(mut self) -> RichTextData {
        self.close_lists();
        RichTextData {
            html: self.html,
            truncated: self.truncated,
            media: Vec::new(),
        }
    }
}

fn to_html(docx: &Docx) -> RichTextData {
    let numberings = NumberingIndex::from_numberings(&docx.numberings);
    let mut body = Body::default();
    for child in &docx.document.children {
        match child {
            DocumentChild::Paragraph(paragraph) => body.paragraph(paragraph, &numberings),
            DocumentChild::Table(table) => body.table(table),
            _ => {}
        }
        if body.truncated {
            break;
        }
    }
    body.finish()
}

fn inline_markup(children: &[ParagraphChild]) -> String {
    let mut markup = String::new();
    for child in children {
        match child {
            ParagraphChild::Run(run) => markup.push_str(&run_markup(run)),
            ParagraphChild::Hyperlink(link) => markup.push_str(&inline_markup(&link.children)),
            _ => {}
        }
    }
    markup
}

fn run_markup(run: &Run) -> String {
    let mut inner = String::new();
    for child in &run.children {
        match child {
            RunChild::Text(text) => escape(&text.text, &mut inner),
            RunChild::Tab(_) | RunChild::PTab(_) => inner.push(' '),
            RunChild::Break(_) | RunChild::CarriageReturn(_) => inner.push_str("<br>"),
            _ => {}
        }
    }
    if inner.trim().is_empty() {
        return inner;
    }
    let property = &run.run_property;
    let mut markup = String::new();
    let tags = [
        (property.bold.as_ref() == Some(&Bold::new()), "b"),
        (property.italic.as_ref() == Some(&Italic::new()), "i"),
        (underlined(property), "u"),
        (
            property.strike.as_ref().is_some_and(|strike| strike.val),
            "s",
        ),
    ];
    for (applies, tag) in tags {
        if applies {
            let _ = write!(markup, "<{tag}>");
        }
    }
    markup.push_str(&inner);
    for (applies, tag) in tags.iter().rev() {
        if *applies {
            let _ = write!(markup, "</{tag}>");
        }
    }
    markup
}

fn underlined(property: &RunProperty) -> bool {
    property
        .underline
        .as_ref()
        .is_some_and(|underline| *underline != Underline::new("none"))
}

struct NumberingIndex {
    by_numbering: HashMap<usize, usize>,
    by_abstract: HashMap<usize, HashMap<usize, bool>>,
}

impl NumberingIndex {
    fn from_numberings(numberings: &Numberings) -> Self {
        let mut by_numbering = HashMap::new();
        for numbering in &numberings.numberings {
            by_numbering
                .entry(numbering.id)
                .or_insert(numbering.abstract_num_id);
        }
        let mut by_abstract = HashMap::new();
        for abstract_num in &numberings.abstract_nums {
            by_abstract.entry(abstract_num.id).or_insert_with(|| {
                let mut levels = HashMap::new();
                for entry in &abstract_num.levels {
                    levels
                        .entry(entry.level)
                        .or_insert(entry.format.val != "bullet");
                }
                levels
            });
        }
        Self {
            by_numbering,
            by_abstract,
        }
    }

    fn is_ordered(&self, id: usize, level: usize) -> bool {
        self.by_numbering
            .get(&id)
            .and_then(|abstract_id| self.by_abstract.get(abstract_id))
            .and_then(|levels| levels.get(&level))
            .is_some_and(|ordered| *ordered)
    }
}

enum Block {
    Paragraph,
    Heading(u8),
    Quote,
}

fn named_block(style: &str) -> Block {
    let style = style.to_ascii_lowercase();
    if let Some(level) = style.strip_prefix("heading") {
        return Block::Heading(level.trim().parse().unwrap_or(6).clamp(1, 6));
    }
    match style.as_str() {
        "title" => Block::Heading(1),
        "subtitle" => Block::Heading(2),
        "quote" | "intensequote" => Block::Quote,
        _ => Block::Paragraph,
    }
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: MIT

//! [`Footer`]: the window footer's status row.

use std::fmt;
use std::rc::Rc;

use rune::{El, Tx, el, row, text};
use strata_kit::look::Look;
use strata_kit::typography::gtk_ui;

use super::count::Count;
use super::marks::{self, FilterMark};
use super::reference::ReferenceState;
use crate::collection::keyboard::RangeKind;

pub const BUTTON_HOVER_ALPHA: f32 = 0.15;
pub const BUTTON_CHECKED_ALPHA: f32 = 0.22;
pub const BUTTON_RING: f32 = 2.0;
pub const BUTTON_RADIUS: f32 = 4.0;
/// GTK's `.shortcut-footer` `min-height`: the footer keeps it at every text size.
pub(super) const CONTENT_HEIGHT: f32 = 24.0;
/// The F1 button's 20 px `min-height` inside its 1 px border.
const BUTTON_HEIGHT: f32 = 22.0;
const FONT_EM: f32 = 0.85;

/// The footer's words. [`FooterLabels::default`] is Strata's English.
#[derive(Clone)]
pub struct FooterLabels {
    pub shortcuts: String,
    pub shortcuts_description: String,
    pub clipboard: String,
    pub clipboard_description: String,
    /// The 10X pill's text, name and caveat.
    pub tenxer: String,
    pub tenxer_name: String,
    pub tenxer_caveat: String,
    /// `filter: %{query}` and `search: %{query}`.
    pub filter: Rc<dyn Fn(&str) -> String>,
    pub search: Rc<dyn Fn(&str) -> String>,
    /// The range marks and their names: ("VISUAL", "Visual select"), ("UNSET", "Visual unset").
    pub visual: (String, String),
    pub unset: (String, String),
}

impl fmt::Debug for FooterLabels {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FooterLabels")
            .field("shortcuts", &self.shortcuts)
            .finish_non_exhaustive()
    }
}

impl Default for FooterLabels {
    fn default() -> Self {
        let caveat = "(experimental feature, under active development)";
        Self {
            shortcuts: "F1 Shortcuts".to_owned(),
            shortcuts_description: "Show all file-view shortcuts (F1)".to_owned(),
            clipboard: "Files on clipboard".to_owned(),
            clipboard_description: "Press Ctrl+V to paste into a supported directory.".to_owned(),
            tenxer: "10X".to_owned(),
            tenxer_name: format!("10xer mode {caveat}"),
            tenxer_caveat: caveat.to_owned(),
            filter: Rc::new(|q| format!("filter: {q}")),
            search: Rc::new(|q| format!("search: {q}")),
            visual: ("VISUAL".to_owned(), "Visual select".to_owned()),
            unset: ("UNSET".to_owned(), "Visual unset".to_owned()),
        }
    }
}

/// Localized sort indicator shown in the footer (`Sorted by <Column>`), split around the field
/// so the field name renders in the accent colour regardless of locale word order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SortIndicator {
    /// Text preceding the sorted column name (muted), may be empty.
    pub prefix: String,
    /// The sorted column name (accent).
    pub field: String,
    /// Text following the sorted column name (muted), may be empty.
    pub suffix: String,
    /// Full localized accessible label read by assistive technology.
    pub accessible: String,
}

type Toggle<S> = (fn(&S) -> &ReferenceState, fn(&mut S) -> &mut ReferenceState);

pub struct Footer<S> {
    key: String,
    shortcuts: Option<Toggle<S>>,
    count: Option<Count>,
    sort_indicator: Option<SortIndicator>,
    clipboard: bool,
    tenxer: bool,
    mark: Option<FilterMark>,
    hit: Option<String>,
    range: Option<RangeKind>,
    flash: Option<El>,
    chord: Option<El>,
    jobs: Option<El>,
    prompt: Option<El>,
    labels: FooterLabels,
}

impl<S: 'static> Footer<S> {
    /// An empty footer keyed `key`.
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            shortcuts: None,
            count: None,
            sort_indicator: None,
            clipboard: false,
            tenxer: false,
            mark: None,
            hit: None,
            range: None,
            flash: None,
            chord: None,
            jobs: None,
            prompt: None,
            labels: FooterLabels::default(),
        }
    }

    pub fn shortcuts(mut self, toggle: Option<Toggle<S>>) -> Self {
        self.shortcuts = toggle;
        self
    }

    /// The item and selection count ([`summary`](super::summary)).
    pub fn count(mut self, count: Option<Count>) -> Self {
        self.count = count;
        self
    }

    /// Optional localized sort indicator (`Sorted by <Column>`) rendered alongside the item count.
    pub fn sort_indicator(mut self, indicator: Option<SortIndicator>) -> Self {
        self.sort_indicator = indicator;
        self
    }

    pub fn clipboard(mut self, on: bool) -> Self {
        self.clipboard = on;
        self
    }

    /// Shows the 10X pill: 10xer mode is on.
    pub fn tenxer(mut self, on: bool) -> Self {
        self.tenxer = on;
        self
    }

    /// The `filter:` or `search:` mark. The count shows the results' total meanwhile.
    pub fn mark(mut self, mark: Option<FilterMark>) -> Self {
        self.mark = mark;
        self
    }

    /// The search hit under the cursor, as a path relative to the searched folder.
    pub fn current_hit(mut self, path: Option<String>) -> Self {
        self.hit = path.filter(|p| !p.is_empty());
        self
    }

    /// The active 10xer range's mark: `VISUAL` or `UNSET`.
    pub fn range(mut self, kind: Option<RangeKind>) -> Self {
        self.range = kind;
        self
    }

    pub fn flash(mut self, flash: Option<El>) -> Self {
        self.flash = flash;
        self
    }

    pub fn chord(mut self, pill: Option<El>) -> Self {
        self.chord = pill;
        self
    }

    pub fn jobs(mut self, jobs: Option<El>) -> Self {
        self.jobs = jobs;
        self
    }

    pub fn prompt(mut self, prompt: Option<El>) -> Self {
        self.prompt = prompt;
        self
    }

    /// The footer's words.
    pub fn labels(mut self, labels: FooterLabels) -> Self {
        self.labels = labels;
        self
    }

    /// The F1 button's key.
    pub fn shortcuts_key(&self) -> String {
        format!("{}-shortcuts", self.key)
    }

    pub fn build(self, s: &S, look: &Look) -> Option<El> {
        let k = &look.kit;
        let base = row()
            .key(self.key.clone())
            .w_full()
            .min_h(CONTENT_HEIGHT + 2.0 * look.space.xs)
            .py(look.space.xs)
            .pl(look.space.xs)
            .pr(look.space.lg)
            .items_center()
            .fill(k.c.bg_deep)
            .border_sides(
                [1.0, 0.0, 0.0, 0.0],
                look.transparency.frosted_border(k.c.border_base),
            )
            // Snap sibling layout changes so appearing or disappearing pills never overlap text.
            .instant_changes();
        if let Some(prompt) = self.prompt {
            return Some(base.child(prompt));
        }
        let left = self.build_left(s, look);
        let has_left = !left.is_empty();
        let right = self.build_right(look);
        if !has_left && right.is_empty() {
            return None;
        }
        let gap = look.space.lg;
        Some(
            base.children(space_items(left, gap, false))
                .child(el().grow(1.0).min_w(0.0))
                .children(space_items(right, gap, has_left)),
        )
    }

    fn build_left(&self, s: &S, look: &Look) -> Vec<El> {
        let mut left = Vec::new();
        if let Some((get, get_mut)) = self.shortcuts {
            left.push(button(
                look,
                self.shortcuts_key(),
                &self.labels,
                get(s).is_open(),
                get_mut,
            ));
        }
        if let Some(path) = self.hit.as_deref() {
            left.push(marks::hit(look, format!("{}-hit", self.key), path));
        }
        left
    }

    fn build_right(self, look: &Look) -> Vec<El> {
        let key = &self.key;
        let labels = &self.labels;
        let mut right = Vec::new();
        if self.clipboard {
            right.push(marks::clipboard(
                look,
                format!("{key}-clipboard"),
                &labels.clipboard,
                &labels.clipboard_description,
            ));
        }
        if let Some(mark) = &self.mark {
            let words = match mark {
                FilterMark::Filter(q) => (labels.filter)(q),
                FilterMark::Search(q) => (labels.search)(q),
            };
            right.push(marks::filter(
                look,
                format!("{key}-mark"),
                words,
                mark.query(),
            ));
        }
        if let Some(kind) = self.range {
            let (words, name) = match kind {
                RangeKind::Select => &labels.visual,
                RangeKind::Unset => &labels.unset,
            };
            right.push(marks::range(look, format!("{key}-range"), words, name));
        }
        right.extend(self.flash);
        if let Some(count) = &self.count {
            right.push(count_el(look, format!("{key}-count"), count));
        }
        if let Some(sort) = &self.sort_indicator {
            right.push(sort_el(look, format!("{key}-sort"), sort));
        }
        right.extend(self.jobs);
        right.extend(self.chord);
        if self.tenxer {
            right.push(marks::tenxer(
                look,
                format!("{key}-tenxer"),
                &labels.tenxer,
                &labels.tenxer_name,
                &labels.tenxer_caveat,
            ));
        }
        right
    }
}

fn count_el(look: &Look, key: String, count: &Count) -> El {
    let k = &look.kit;
    let Some((name, suffix)) = count.parts() else {
        return text(count.text.clone())
            .key(key)
            .role("status")
            .label(count.text.clone())
            .description(count.description.clone())
            .font(font(look))
            .color(k.c.text_base)
            .truncate_middle()
            .shrink()
            .min_w(0.0);
    };
    row()
        .key(key.clone())
        .role("status")
        .label(count.text.clone())
        .description(count.description.clone())
        .items_center()
        .shrink()
        .min_w(0.0)
        .clip_soft(0.0)
        .child(
            text(name.to_owned())
                .key(format!("{key}-name"))
                .font(font(look))
                .color(k.c.text_base)
                .truncate_middle()
                .shrink()
                .min_w(0.0)
                .a11y_hidden(),
        )
        .child(
            text(suffix.to_owned())
                .key(format!("{key}-suffix"))
                .font(font(look))
                .color(k.c.text_base)
                .a11y_hidden(),
        )
}

fn sort_el(look: &Look, key: String, sort: &SortIndicator) -> El {
    let k = &look.kit;
    let style = font(look);
    let mut node = row()
        .key(key.clone())
        .role("status")
        .label(sort.accessible.clone())
        .items_center()
        .shrink()
        .min_w(0.0)
        .clip_soft(0.0);
    if !sort.prefix.is_empty() {
        node = node.child(
            text(sort.prefix.clone())
                .key(format!("{key}-prefix"))
                .font(style)
                .color(k.c.text_muted)
                .a11y_hidden(),
        );
    }
    if !sort.field.is_empty() {
        node = node.child(
            text(sort.field.clone())
                .key(format!("{key}-field"))
                .font(style)
                .color(k.c.text_accent)
                .truncate()
                .shrink()
                .min_w(0.0)
                .a11y_hidden(),
        );
    }
    if !sort.suffix.is_empty() {
        node = node.child(
            text(sort.suffix.clone())
                .key(format!("{key}-suffix"))
                .font(style)
                .color(k.c.text_muted)
                .a11y_hidden(),
        );
    }
    node
}

fn space_items(items: Vec<El>, gap: f32, lead_first: bool) -> impl Iterator<Item = El> {
    items.into_iter().enumerate().map(move |(i, item)| {
        if i > 0 || lead_first {
            item.ml(gap)
        } else {
            item
        }
    })
}

/// The F1 Shortcuts toggle button.
fn button<S: 'static>(
    look: &Look,
    key: String,
    labels: &FooterLabels,
    open: bool,
    get_mut: fn(&mut S) -> &mut ReferenceState,
) -> El {
    let k = &look.kit;
    let accent = k.c.text_accent;
    let b = row()
        .key(key)
        .role("button")
        .label(labels.shortcuts.clone())
        .description(labels.shortcuts_description.clone())
        .checked(open)
        .focusable(true)
        .h(BUTTON_HEIGHT)
        .px(look.space.sm)
        .items_center()
        .shrink()
        .min_w(0.0)
        .radius(look.round(BUTTON_RADIUS))
        .border(
            1.0,
            if open {
                accent
            } else {
                rune::Color::TRANSPARENT
            },
        )
        .hover(k.alpha(accent, BUTTON_HOVER_ALPHA))
        .press(k.alpha(accent, BUTTON_CHECKED_ALPHA))
        .focus_ring(BUTTON_RING, -BUTTON_RING, accent)
        .press_on_return()
        .on_press_tx(move |s: &mut S, _tx: &mut Tx| get_mut(s).toggle())
        .child(
            text(labels.shortcuts.clone())
                .font(font(look))
                .color(k.c.text_base)
                .truncate()
                .a11y_hidden(),
        );
    if open {
        b.fill(k.alpha(accent, BUTTON_CHECKED_ALPHA))
    } else {
        b
    }
}

/// GTK's `.shortcut-footer` `font-size: 0.85em`.
fn font(look: &Look) -> rune::TextStyle {
    let ui = look.kit.ty.ui;
    gtk_ui(ui, FONT_EM, ui.weight)
}

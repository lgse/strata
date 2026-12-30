// SPDX-License-Identifier: MIT

//! Custom plugin-column sorting over [`super::Column`]'s permutation layer (`shown` / `back`).

use std::{borrow::Cow, cmp::Ordering, sync::Arc};

use strata_core::model::{NameComparison, SortDirection};
use strata_plugin_ir::ColumnCell;

use super::Row;
use crate::plugins::ComposedDirectoryAnnotation;

#[derive(Clone, Debug)]
pub(crate) struct PluginSortPlan {
    pub(crate) column_id: String,
    pub(crate) direction: SortDirection,
    pub(crate) default_sort_rank: Option<f64>,
    pub(crate) folders_first: bool,
    pub(crate) name_comparison: NameComparison,
    pub(crate) annotation: Option<Arc<ComposedDirectoryAnnotation>>,
}

impl PluginSortPlan {
    /// Plugin column ids are `plugin:<plugin_id>:<col_key>`.
    pub(crate) fn belongs_to_plugin(&self, plugin_id: &str) -> bool {
        self.column_id
            .strip_prefix("plugin:")
            .and_then(|rest| rest.strip_prefix(plugin_id))
            .is_some_and(|rest| rest.starts_with(':'))
    }
}

impl PartialEq for PluginSortPlan {
    fn eq(&self, other: &Self) -> bool {
        self.column_id == other.column_id
            && self.direction == other.direction
            && self.default_sort_rank.map(f64::to_bits) == other.default_sort_rank.map(f64::to_bits)
            && self.folders_first == other.folders_first
            && self.name_comparison == other.name_comparison
            && match (&self.annotation, &other.annotation) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            }
    }
}

pub(super) fn sort_shown(
    rows: &[Row],
    shown: &mut [usize],
    back: &mut Vec<usize>,
    plan: &PluginSortPlan,
) {
    if shown.len() > 1 {
        let mut prepared: Vec<Prepared<'_>> = shown
            .iter()
            .map(|&position| Prepared::new(&rows[position], position, plan))
            .collect();
        prepared.sort_by(|left, right| {
            compare_prepared(
                left,
                right,
                &rows[left.position],
                &rows[right.position],
                plan,
            )
        });
        for (slot, item) in shown.iter_mut().zip(&prepared) {
            *slot = item.position;
        }
    }
    back.clear();
    back.resize(rows.len(), usize::MAX);
    for (shown_index, &position) in shown.iter().enumerate() {
        back[position] = shown_index;
    }
}

struct Prepared<'a> {
    position: usize,
    rank: Option<f64>,
    sort_text: Option<(&'a str, Cow<'a, str>)>,
    is_folder: bool,
    folded_name: Cow<'a, str>,
}

impl<'a> Prepared<'a> {
    fn new(row: &'a Row, position: usize, plan: &'a PluginSortPlan) -> Self {
        let cell = cell_for(row, plan);
        let rank = effective_rank(cell, plan.default_sort_rank);
        Self {
            position,
            rank,
            sort_text: sort_text_for(cell, rank.is_none()).map(|text| (text, fold_name(text))),
            is_folder: row.is_folder(),
            folded_name: if plan.name_comparison.case_sensitive {
                Cow::Borrowed("")
            } else {
                fold_name(row.name_str())
            },
        }
    }
}

fn compare_prepared(
    left: &Prepared<'_>,
    right: &Prepared<'_>,
    left_row: &Row,
    right_row: &Row,
    plan: &PluginSortPlan,
) -> Ordering {
    compare_ranks(left.rank, right.rank, plan.direction)
        .then_with(|| compare_sort_texts(left, right, plan.direction))
        .then_with(|| compare_folders_first(left, right, plan.folders_first))
        .then_with(|| {
            compare_names(
                left_row.name_str(),
                right_row.name_str(),
                &left.folded_name,
                &right.folded_name,
                plan.name_comparison,
            )
        })
        .then_with(|| left_row.id.cmp(&right_row.id))
}

fn cell_for<'a>(row: &Row, plan: &'a PluginSortPlan) -> Option<&'a ColumnCell> {
    plan.annotation
        .as_deref()?
        .items
        .get(row.native_name().as_ref())?
        .cells
        .get(&plan.column_id)
}

fn effective_rank(cell: Option<&ColumnCell>, default_rank: Option<f64>) -> Option<f64> {
    cell.and_then(|c| c.sort_rank).or(default_rank)
}

fn compare_ranks(left: Option<f64>, right: Option<f64>, direction: SortDirection) -> Ordering {
    match (left, right) {
        (Some(a), Some(b)) => direct(a.total_cmp(&b), direction),
        // Unranked items always sort after ranked items regardless of sort direction.
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn compare_sort_texts(
    left: &Prepared<'_>,
    right: &Prepared<'_>,
    direction: SortDirection,
) -> Ordering {
    match (&left.sort_text, &right.sort_text) {
        (Some((a, a_folded)), Some((b, b_folded))) => direct(
            natural_compare(a_folded.as_bytes(), b_folded.as_bytes(), false).then_with(|| a.cmp(b)),
            direction,
        ),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn sort_text_for(cell: Option<&ColumnCell>, fallback_to_text: bool) -> Option<&str> {
    let cell = cell?;
    cell.sort_text
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            fallback_to_text
                .then_some(cell.text.as_str())
                .filter(|s| !s.is_empty())
        })
}

fn compare_folders_first(
    left: &Prepared<'_>,
    right: &Prepared<'_>,
    folders_first: bool,
) -> Ordering {
    if !folders_first {
        return Ordering::Equal;
    }
    right.is_folder.cmp(&left.is_folder)
}

fn direct(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

fn compare_names(
    left: &str,
    right: &str,
    left_folded: &str,
    right_folded: &str,
    comparison: NameComparison,
) -> Ordering {
    let (left_bytes, right_bytes) = if comparison.case_sensitive {
        (left.as_bytes(), right.as_bytes())
    } else {
        (left_folded.as_bytes(), right_folded.as_bytes())
    };
    let ordering = if comparison.natural {
        natural_compare(left_bytes, right_bytes, comparison.case_sensitive)
    } else {
        left_bytes.cmp(right_bytes)
    };
    ordering.then_with(|| left.cmp(right))
}

fn fold_name(name: &str) -> Cow<'_, str> {
    if name.is_ascii() {
        if name.bytes().all(|byte| !byte.is_ascii_uppercase()) {
            Cow::Borrowed(name)
        } else {
            Cow::Owned(name.to_ascii_lowercase())
        }
    } else if name
        .chars()
        .all(|c| c.to_lowercase().eq(std::iter::once(c)))
    {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.to_lowercase())
    }
}

fn natural_compare(left: &[u8], right: &[u8], case_sensitive: bool) -> Ordering {
    let (mut li, mut ri) = (0, 0);
    while li < left.len() && ri < right.len() {
        if left[li].is_ascii_digit() && right[ri].is_ascii_digit() {
            let (cmp, next_l, next_r) = compare_number_runs(left, li, right, ri);
            if cmp != Ordering::Equal {
                return cmp;
            }
            li = next_l;
            ri = next_r;
        } else {
            let lb = fold_byte(left[li], case_sensitive);
            let rb = fold_byte(right[ri], case_sensitive);
            if lb != rb {
                return lb.cmp(&rb);
            }
            li += 1;
            ri += 1;
        }
    }
    left.len().cmp(&right.len())
}

fn compare_number_runs(
    left: &[u8],
    li: usize,
    right: &[u8],
    ri: usize,
) -> (Ordering, usize, usize) {
    let (lv, lo) = take_number(left, li);
    let (rv, ro) = take_number(right, ri);
    let cmp = lv
        .len()
        .cmp(&rv.len())
        .then_with(|| lv.cmp(rv))
        .then_with(|| left[li..lo].cmp(&right[ri..ro]));
    (cmp, lo, ro)
}

fn take_number(bytes: &[u8], start: usize) -> (&[u8], usize) {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
    }
    let mut significant = start;
    while significant < end && bytes[significant] == b'0' {
        significant += 1;
    }
    (&bytes[significant..end], end)
}

fn fold_byte(byte: u8, case_sensitive: bool) -> u8 {
    if case_sensitive {
        byte
    } else {
        byte.to_ascii_lowercase()
    }
}

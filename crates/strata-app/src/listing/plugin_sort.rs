// SPDX-License-Identifier: MIT

//! Custom plugin-column sorting over [`super::Column`]'s permutation layer (`shown` / `back`).

use std::{cmp::Ordering, sync::Arc};

use strata_core::model::{NameComparison, SortDirection};
use strata_plugin_ir::ColumnCell;

use super::Row;
use crate::plugins::ComposedDirectoryAnnotation;

/// Snapshot of everything [`super::Column`] needs to sort its rows by an active plugin column.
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
    /// Returns whether this sort plan belongs to `plugin_id` (`plugin:<plugin_id>:<col_key>`).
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

/// Sorts `shown` in place according to `plan` and populates `back` with reverse indices.
pub(super) fn sort_shown(
    rows: &[Row],
    shown: &mut [usize],
    back: &mut Vec<usize>,
    plan: &PluginSortPlan,
) {
    shown.sort_by(|&a, &b| compare_rows(&rows[a], &rows[b], plan));
    back.clear();
    back.resize(rows.len(), usize::MAX);
    for (shown_index, &position) in shown.iter().enumerate() {
        back[position] = shown_index;
    }
}

pub(super) fn compare_rows(left: &Row, right: &Row, plan: &PluginSortPlan) -> Ordering {
    let left_cell = cell_for(left, plan);
    let right_cell = cell_for(right, plan);
    let left_rank = effective_rank(left_cell, plan.default_sort_rank);
    let right_rank = effective_rank(right_cell, plan.default_sort_rank);

    compare_ranks(left_rank, right_rank, plan.direction)
        .then_with(|| {
            compare_sort_texts(
                sort_text_for(left_cell, left_rank.is_none()),
                sort_text_for(right_cell, right_rank.is_none()),
                plan.direction,
            )
        })
        .then_with(|| compare_folders_first(left, right, plan.folders_first))
        .then_with(|| compare_names(&left.name, &right.name, plan.name_comparison))
        .then_with(|| left.id.cmp(&right.id))
}

fn cell_for<'a>(row: &Row, plan: &'a PluginSortPlan) -> Option<&'a ColumnCell> {
    plan.annotation
        .as_deref()?
        .items
        .get(row.native_name())?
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
    left: Option<&str>,
    right: Option<&str>,
    direction: SortDirection,
) -> Ordering {
    match (left, right) {
        (Some(a), Some(b)) => direct(compare_natural_ci(a, b), direction),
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

fn compare_folders_first(left: &Row, right: &Row, folders_first: bool) -> Ordering {
    if !folders_first {
        return Ordering::Equal;
    }
    right.is_folder().cmp(&left.is_folder())
}

fn direct(ordering: Ordering, direction: SortDirection) -> Ordering {
    match direction {
        SortDirection::Ascending => ordering,
        SortDirection::Descending => ordering.reverse(),
    }
}

fn compare_natural_ci(left: &str, right: &str) -> Ordering {
    compare_names(
        left,
        right,
        NameComparison {
            natural: true,
            case_sensitive: false,
        },
    )
}

fn compare_names(left: &str, right: &str, comparison: NameComparison) -> Ordering {
    let (left_folded, right_folded);
    let (left_bytes, right_bytes) = if comparison.case_sensitive {
        (left.as_bytes(), right.as_bytes())
    } else {
        left_folded = fold_name(left);
        right_folded = fold_name(right);
        (left_folded.as_bytes(), right_folded.as_bytes())
    };
    let ordering = if comparison.natural {
        natural_compare(left_bytes, right_bytes, comparison.case_sensitive)
    } else {
        left_bytes.cmp(right_bytes)
    };
    ordering.then_with(|| left.cmp(right))
}

fn fold_name(name: &str) -> String {
    if name.is_ascii() {
        name.to_ascii_lowercase()
    } else {
        name.to_lowercase()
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

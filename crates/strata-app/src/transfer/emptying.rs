// SPDX-License-Identifier: MIT

//! Empty Trash's card: no `Browser` runs that operation, so [`crate::trash::empty`] drives it.

use rune::Tx;
use strata_components::progress_dock::{OpId, OpSpec, REVEAL_DELAY};
use strata_core::i18n::tr;
use strata_kit::icons::IconName;

use super::dock::removal_sample;
use crate::App;

pub(crate) fn start(app: &mut App, tx: &mut Tx) -> OpId {
    let ops = &mut app.progress_dock.ops;
    let op_id = ops.allocate_id();
    let mut spec = OpSpec::new(
        IconName::Trash,
        tr("Emptying Trash"),
        tr("Permanent deletion"),
    );
    spec.cancel_label = tr("Cancel emptying Trash");
    spec.reveal_after = REVEAL_DELAY;
    ops.dock.start(op_id, spec, tx);
    progress(app, op_id, (0, 0), tx);
    op_id
}

pub(crate) fn progress(
    app: &mut App,
    op_id: OpId,
    (done, total): (usize, usize),
    tx: &mut Tx,
) -> bool {
    let now = tx.clock();
    let sample = removal_sample(done, total);
    app.progress_dock.ops.dock.progress(op_id, sample, now, tx)
}

pub(crate) fn complete(app: &mut App, op_id: OpId, tx: &mut Tx) {
    let title = tr("Deletion complete");
    app.progress_dock.ops.dock.complete(op_id, title, tx);
}

pub(crate) fn remove(app: &mut App, op_id: OpId) {
    app.progress_dock.ops.dock.remove(op_id);
}

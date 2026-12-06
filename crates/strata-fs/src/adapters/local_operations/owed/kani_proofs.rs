// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proofs for `owed` (`Batches`, `Batch`, `keep_earliest`,
//! `BatchFlushing`, `BatchDeleting`, `EntryDeleting`) using Kani/CBMC.

use std::time::Duration;

use super::{BarrierLike, Batch, Batches, Limits, OwedCore};

/// Zero-allocation, scalar-slot replacement for `Vec<T>` under `#[cfg(kani)]`
/// so CBMC avoids symbolic array-element pointer aliasing and heap growth.
pub(super) struct StackVec<T> {
    s0: Option<T>,
    s1: Option<T>,
    s2: Option<T>,
    s3: Option<T>,
    len: usize,
}

impl<T> Default for StackVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> StackVec<T> {
    pub(super) fn new() -> Self {
        Self {
            s0: None,
            s1: None,
            s2: None,
            s3: None,
            len: 0,
        }
    }

    pub(super) fn with_capacity(_capacity: usize) -> Self {
        Self::new()
    }

    pub(super) fn push(&mut self, value: T) {
        match self.len {
            0 => self.s0 = Some(value),
            1 => self.s1 = Some(value),
            2 => self.s2 = Some(value),
            3 => self.s3 = Some(value),
            _ => panic!("StackVec capacity exceeded"),
        }
        self.len += 1;
    }

    pub(super) fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        self.len -= 1;
        match self.len {
            0 => self.s0.take(),
            1 => self.s1.take(),
            2 => self.s2.take(),
            3 => self.s3.take(),
            _ => unreachable!(),
        }
    }

    pub(super) fn swap_remove(&mut self, index: usize) -> T {
        assert!(index < self.len);
        let last = self.pop().expect("occupied last slot");
        if index == self.len {
            return last;
        }
        match index {
            0 => self.s0.replace(last).expect("occupied slot 0"),
            1 => self.s1.replace(last).expect("occupied slot 1"),
            2 => self.s2.replace(last).expect("occupied slot 2"),
            _ => unreachable!(),
        }
    }

    pub(super) fn update_at(&mut self, index: usize, f: impl FnOnce(&mut T)) {
        assert!(index < self.len);
        match index {
            0 => f(self.s0.as_mut().expect("occupied slot 0")),
            1 => f(self.s1.as_mut().expect("occupied slot 1")),
            2 => f(self.s2.as_mut().expect("occupied slot 2")),
            3 => f(self.s3.as_mut().expect("occupied slot 3")),
            _ => unreachable!(),
        }
    }

    pub(super) fn get(&self, index: usize) -> &T {
        assert!(index < self.len);
        match index {
            0 => self.s0.as_ref().expect("occupied slot 0"),
            1 => self.s1.as_ref().expect("occupied slot 1"),
            2 => self.s2.as_ref().expect("occupied slot 2"),
            3 => self.s3.as_ref().expect("occupied slot 3"),
            _ => unreachable!(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn iter(&self) -> StackIter<'_, T> {
        StackIter { vec: self, pos: 0 }
    }
}

pub(super) struct StackIter<'a, T> {
    vec: &'a StackVec<T>,
    pos: usize,
}

impl<'a, T> Iterator for StackIter<'a, T> {
    type Item = &'a T;

    fn next(&mut self) -> Option<&'a T> {
        if self.pos >= self.vec.len {
            return None;
        }
        let pos = self.pos;
        self.pos += 1;
        match pos {
            0 => self.vec.s0.as_ref(),
            1 => self.vec.s1.as_ref(),
            2 => self.vec.s2.as_ref(),
            3 => self.vec.s3.as_ref(),
            _ => None,
        }
    }
}

pub(super) struct StackIntoIter<T> {
    s0: Option<T>,
    s1: Option<T>,
    s2: Option<T>,
    s3: Option<T>,
    pos: usize,
    len: usize,
}

impl<T> Iterator for StackIntoIter<T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        if self.pos >= self.len {
            return None;
        }
        let pos = self.pos;
        self.pos += 1;
        match pos {
            0 => self.s0.take(),
            1 => self.s1.take(),
            2 => self.s2.take(),
            3 => self.s3.take(),
            _ => None,
        }
    }
}

impl<T> IntoIterator for StackVec<T> {
    type Item = T;
    type IntoIter = StackIntoIter<T>;

    fn into_iter(self) -> StackIntoIter<T> {
        StackIntoIter {
            s0: self.s0,
            s1: self.s1,
            s2: self.s2,
            s3: self.s3,
            pos: 0,
            len: self.len,
        }
    }
}

impl<T> FromIterator<T> for StackVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut out = Self::new();
        for item in iter {
            out.push(item);
        }
        out
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct KBarrier {
    mount: u8,
    dir: u8,
    opened: u8,
    sync_fs: bool,
    sync_dir: bool,
}

impl BarrierLike for KBarrier {
    type Key = u8;

    fn mount_key(&self) -> u8 {
        self.mount
    }

    fn covers_same_target(&self, other: &Self) -> bool {
        self.mount == other.mount && (!(self.sync_dir || other.sync_dir) || self.dir == other.dir)
    }

    fn precedes(&self, other: &Self) -> bool {
        self.opened < other.opened
    }

    fn flushes(&self) -> bool {
        self.sync_fs || self.sync_dir
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct KDeletion {
    item: u8,
    step: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct FlushRecord {
    tick: u8,
    barrier: KBarrier,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct DeleteRecord {
    tick: u8,
    deletion: KDeletion,
}

struct TraceOps {
    tick: u8,
    flushes: [Option<FlushRecord>; 6],
    flush_len: usize,
    deletes: [Option<DeleteRecord>; 6],
    delete_len: usize,
    flush_fail_mask: u8,
    delete_fail_mask: u8,
    flush_calls: u8,
}

impl TraceOps {
    fn new(flush_fail_mask: u8, delete_fail_mask: u8) -> Self {
        Self {
            tick: 0,
            flushes: [None; 6],
            flush_len: 0,
            deletes: [None; 6],
            delete_len: 0,
            flush_fail_mask,
            delete_fail_mask,
            flush_calls: 0,
        }
    }

    fn push_flush(&mut self, record: FlushRecord) {
        match self.flush_len {
            0 => self.flushes[0] = Some(record),
            1 => self.flushes[1] = Some(record),
            2 => self.flushes[2] = Some(record),
            3 => self.flushes[3] = Some(record),
            4 => self.flushes[4] = Some(record),
            5 => self.flushes[5] = Some(record),
            _ => panic!("flush trace overflow"),
        }
        self.flush_len += 1;
    }

    fn push_delete(&mut self, record: DeleteRecord) {
        match self.delete_len {
            0 => self.deletes[0] = Some(record),
            1 => self.deletes[1] = Some(record),
            2 => self.deletes[2] = Some(record),
            3 => self.deletes[3] = Some(record),
            4 => self.deletes[4] = Some(record),
            5 => self.deletes[5] = Some(record),
            _ => panic!("delete trace overflow"),
        }
        self.delete_len += 1;
    }

    fn close_single_batch(&mut self, batch: Batch<u8, KBarrier, Option<KDeletion>, u64>) {
        let mut flushing = batch.into_flushing();
        while let Some(barrier) = flushing.next_barrier() {
            let tick = self.tick;
            self.tick += 1;
            self.push_flush(FlushRecord { tick, barrier });
        }
        let mut deleting = flushing.into_deleting::<u8>();
        while let Some(mut entry) = deleting.next_entry() {
            if let Some(deletion) = entry.next_deletion() {
                let tick = self.tick;
                self.tick += 1;
                self.push_delete(DeleteRecord { tick, deletion });
                entry.record(Ok(()));
            }
            assert!(entry.next_deletion().is_none());
            deleting.finish_entry(entry);
        }
        let _ = deleting.finish();
    }

    fn close_batch<T, D: IntoIterator<Item = KDeletion>>(
        &mut self,
        batch: Batch<T, KBarrier, D, u64>,
    ) -> StackVec<(T, Result<(), u8>)> {
        let mut flushing = batch.into_flushing();
        while let Some(barrier) = flushing.next_barrier() {
            let idx = self.flush_calls;
            self.flush_calls += 1;
            let tick = self.tick;
            self.tick += 1;
            self.push_flush(FlushRecord { tick, barrier });
            if idx < 8 && (self.flush_fail_mask & (1u8 << idx)) != 0 {
                let err = 100 + idx;
                return flushing.fail(&err, |_, err| *err);
            }
        }
        let mut deleting = flushing.into_deleting();
        while let Some(mut entry) = deleting.next_entry() {
            while let Some(deletion) = entry.next_deletion() {
                let tick = self.tick;
                self.tick += 1;
                self.push_delete(DeleteRecord { tick, deletion });
                let bit = deletion.item * 2 + deletion.step;
                let res = if bit < 8 && (self.delete_fail_mask & (1u8 << bit)) != 0 {
                    Err(10 + bit)
                } else {
                    Ok(())
                };
                entry.record(res);
            }
            deleting.finish_entry(entry);
        }
        deleting.finish()
    }
}

fn any_barrier_for(mount_sync_fs: [bool; 2], mount_sync_dir: [bool; 2]) -> KBarrier {
    let mount: u8 = kani::any();
    let dir: u8 = kani::any();
    let opened: u8 = kani::any();
    kani::assume(mount <= 1);
    kani::assume(dir <= 1);
    kani::assume(opened <= 3);
    KBarrier {
        mount,
        dir,
        opened,
        sync_fs: mount_sync_fs[usize::from(mount)],
        sync_dir: mount_sync_dir[usize::from(mount)],
    }
}

fn flush_matches_dir(
    rec: Option<FlushRecord>,
    required: KBarrier,
    added_tick: u8,
    delete_tick: u8,
) -> bool {
    matches!(
        rec,
        Some(rec)
            if rec.tick >= added_tick
                && rec.tick < delete_tick
                && rec.barrier.mount == required.mount
                && rec.barrier.dir == required.dir
                && rec.barrier.opened <= required.opened
    )
}

fn flush_matches_fs(
    rec: Option<FlushRecord>,
    required: KBarrier,
    added_tick: u8,
    delete_tick: u8,
) -> bool {
    matches!(
        rec,
        Some(rec)
            if rec.tick >= added_tick
                && rec.tick < delete_tick
                && rec.barrier.mount == required.mount
                && rec.barrier.opened <= required.opened
    )
}

fn assert_barrier_dominated_before(
    ops: &TraceOps,
    required: KBarrier,
    added_tick: u8,
    delete_tick: u8,
) {
    if required.sync_dir {
        let dir_ok = flush_matches_dir(ops.flushes[0], required, added_tick, delete_tick)
            || flush_matches_dir(ops.flushes[1], required, added_tick, delete_tick)
            || flush_matches_dir(ops.flushes[2], required, added_tick, delete_tick)
            || flush_matches_dir(ops.flushes[3], required, added_tick, delete_tick)
            || flush_matches_dir(ops.flushes[4], required, added_tick, delete_tick)
            || flush_matches_dir(ops.flushes[5], required, added_tick, delete_tick);
        assert!(
            dir_ok,
            "DURABILITY BUG: target directory requiring sync_dir was not flushed with an equal-or-earlier barrier before deleting source"
        );
    }
    if required.sync_fs {
        let fs_ok = flush_matches_fs(ops.flushes[0], required, added_tick, delete_tick)
            || flush_matches_fs(ops.flushes[1], required, added_tick, delete_tick)
            || flush_matches_fs(ops.flushes[2], required, added_tick, delete_tick)
            || flush_matches_fs(ops.flushes[3], required, added_tick, delete_tick)
            || flush_matches_fs(ops.flushes[4], required, added_tick, delete_tick)
            || flush_matches_fs(ops.flushes[5], required, added_tick, delete_tick);
        assert!(
            fs_ok,
            "DURABILITY BUG: mount requiring sync_fs was not flushed with an equal-or-earlier barrier before deleting source"
        );
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_verify_batch_top_level_durability_dominance() {
    let mount_sync_fs = [kani::any(), kani::any()];
    let mount_sync_dir = [kani::any(), kani::any()];

    let b0 = any_barrier_for(mount_sync_fs, mount_sync_dir);
    let b1 = any_barrier_for(mount_sync_fs, mount_sync_dir);
    let b2 = any_barrier_for(mount_sync_fs, mount_sync_dir);
    let barriers = [b0, b1, b2];
    let flush_after_0: bool = kani::any();

    let mut batches: Batches<u8, KBarrier, Option<KDeletion>, u64> = Batches::new();
    let mut ops = TraceOps::new(0, 0);
    let mut added_tick = [0u8; 3];

    added_tick[0] = ops.tick;
    batches.add(
        0,
        OwedCore {
            barrier: Some(b0),
            nested: StackVec::new(),
            deletions: Some(KDeletion { item: 0, step: 0 }),
        },
        1,
        0,
    );

    if flush_after_0 {
        for batch in batches.take(|_| true) {
            ops.close_single_batch(batch);
        }
    }

    added_tick[1] = ops.tick;
    batches.add(
        1,
        OwedCore {
            barrier: Some(b1),
            nested: StackVec::new(),
            deletions: Some(KDeletion { item: 1, step: 0 }),
        },
        1,
        1,
    );

    added_tick[2] = ops.tick;
    batches.add(
        2,
        OwedCore {
            barrier: Some(b2),
            nested: StackVec::new(),
            deletions: Some(KDeletion { item: 2, step: 0 }),
        },
        1,
        2,
    );

    for batch in batches.take(|_| true) {
        ops.close_single_batch(batch);
    }

    assert_eq!(ops.delete_len, 3);
    for i in 0..ops.delete_len {
        let rec = ops.deletes[i].expect("recorded delete");
        let item = usize::from(rec.deletion.item);
        assert_barrier_dominated_before(&ops, barriers[item], added_tick[item], rec.tick);
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_verify_batch_nested_durability_dominance() {
    let mount_sync_fs = [kani::any(), kani::any()];
    let mount_sync_dir = [kani::any(), kani::any()];

    let top0 = kani::any::<bool>().then(|| any_barrier_for(mount_sync_fs, mount_sync_dir));
    let top1 = kani::any::<bool>().then(|| any_barrier_for(mount_sync_fs, mount_sync_dir));
    let nested0 = any_barrier_for(mount_sync_fs, mount_sync_dir);
    let nested1 = any_barrier_for(mount_sync_fs, mount_sync_dir);

    let tops = [top0, top1];
    let nesteds = [nested0, nested1];

    let mut batches: Batches<u8, KBarrier, Option<KDeletion>, u64> = Batches::new();
    let mut ops = TraceOps::new(0, 0);
    let mut added_tick = [0u8; 2];

    added_tick[0] = ops.tick;
    let mut n0 = StackVec::new();
    n0.push(nested0);
    batches.add(
        0,
        OwedCore {
            barrier: top0,
            nested: n0,
            deletions: Some(KDeletion { item: 0, step: 0 }),
        },
        1,
        0,
    );

    added_tick[1] = ops.tick;
    let mut n1 = StackVec::new();
    n1.push(nested1);
    batches.add(
        1,
        OwedCore {
            barrier: top1,
            nested: n1,
            deletions: Some(KDeletion { item: 1, step: 0 }),
        },
        1,
        1,
    );

    for batch in batches.take(|_| true) {
        ops.close_single_batch(batch);
    }

    assert_eq!(ops.delete_len, 2);
    for i in 0..ops.delete_len {
        let rec = ops.deletes[i].expect("recorded delete");
        let item = usize::from(rec.deletion.item);
        if let Some(top) = tops[item] {
            assert_barrier_dominated_before(&ops, top, added_tick[item], rec.tick);
        }
        assert_barrier_dominated_before(&ops, nesteds[item], added_tick[item], rec.tick);
    }
}

fn build_close_test_batch(has_nested: bool) -> Batch<u8, KBarrier, [KDeletion; 2], u64> {
    let mut batch = Batch::new(Some(0), 0);
    let mut n0 = StackVec::new();
    if has_nested {
        n0.push(KBarrier {
            mount: 1,
            dir: 0,
            opened: 1,
            sync_fs: true,
            sync_dir: false,
        });
    }
    batch.add(
        0,
        OwedCore {
            barrier: Some(KBarrier {
                mount: 0,
                dir: 0,
                opened: 0,
                sync_fs: true,
                sync_dir: false,
            }),
            nested: n0,
            deletions: [
                KDeletion { item: 0, step: 0 },
                KDeletion { item: 0, step: 1 },
            ],
        },
        1,
    );
    batch.add(
        1,
        OwedCore {
            barrier: Some(KBarrier {
                mount: 0,
                dir: 0,
                opened: 2,
                sync_fs: true,
                sync_dir: false,
            }),
            nested: StackVec::new(),
            deletions: [
                KDeletion { item: 1, step: 0 },
                KDeletion { item: 1, step: 1 },
            ],
        },
        1,
    );
    batch
}

fn find_delete_tick(ops: &TraceOps, entry: u8, step: u8) -> Option<u8> {
    for i in 0..ops.delete_len {
        if let Some(rec) = ops.deletes[i]
            && rec.deletion.item == entry
            && rec.deletion.step == step
        {
            return Some(rec.tick);
        }
    }
    None
}

fn assert_entry_deletes_ordered(
    ops: &TraceOps,
    entry: u8,
    delete_fail_mask: u8,
    result: &Result<(), u8>,
) {
    let fail_step0 = (delete_fail_mask & (1u8 << (entry * 2))) != 0;
    let fail_step1 = (delete_fail_mask & (1u8 << (entry * 2 + 1))) != 0;
    let tick0 = find_delete_tick(ops, entry, 0);
    let tick1 = find_delete_tick(ops, entry, 1);

    assert!(
        tick0.is_some(),
        "first deletion of every entry must run after flush Ok"
    );
    if fail_step0 {
        assert!(
            tick1.is_none(),
            "second deletion must NOT run after first failed"
        );
        assert!(result.is_err());
    } else {
        assert!(
            tick1.is_some_and(|t1| tick0.unwrap() < t1),
            "second deletion must run after first"
        );
        assert_eq!(result.is_ok(), !fail_step1);
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_verify_batch_close_flush_before_delete_and_stop_on_error() {
    let has_nested: bool = kani::any();
    let flush_fail_mask: u8 = kani::any();
    let delete_fail_mask: u8 = kani::any();
    kani::assume(flush_fail_mask < 4);
    kani::assume(delete_fail_mask < 16);

    let batch = build_close_test_batch(has_nested);
    let mut ops = TraceOps::new(flush_fail_mask, delete_fail_mask);
    let results = ops.close_batch(batch);

    assert_eq!(results.len(), 2);
    assert_eq!(results.get(0).0, 0);
    assert_eq!(results.get(1).0, 1);

    let barrier_count = if has_nested { 2u8 } else { 1u8 };
    let flush_failed = (flush_fail_mask & 1) != 0 || (has_nested && (flush_fail_mask & 2) != 0);

    if flush_failed {
        assert_eq!(
            ops.delete_len, 0,
            "SAFETY BUG: deletion executed despite failed durability barrier"
        );
        let expected_flushes = if (flush_fail_mask & 1) != 0 { 1 } else { 2 };
        assert_eq!(ops.flush_len, expected_flushes);
        assert!(results.get(0).1.is_err());
        assert!(results.get(1).1.is_err());
        return;
    }

    assert_eq!(ops.flush_len, usize::from(barrier_count));
    let last_flush_tick = ops.flushes[ops.flush_len - 1].expect("flush").tick;
    for i in 0..ops.delete_len {
        let del = ops.deletes[i].expect("delete");
        assert!(
            del.tick > last_flush_tick,
            "SAFETY BUG: deletion ran before all batch barriers finished flushing"
        );
    }

    for entry in 0..2u8 {
        assert_entry_deletes_ordered(
            &ops,
            entry,
            delete_fail_mask,
            &results.get(usize::from(entry)).1,
        );
    }
}

#[kani::proof]
#[kani::unwind(5)]
fn kani_verify_batch_due_and_any_flushes() {
    let has_key: bool = kani::any();
    let key = has_key.then_some(0u8);
    let mut batch: Batch<u8, KBarrier, (), u64> = Batch::new(key, 0);

    let mount_sync_fs = [kani::any(), kani::any()];
    let mount_sync_dir = [kani::any(), kani::any()];

    let items: usize = kani::any();
    kani::assume(items >= 1 && items <= 3);

    let mut total_bytes = 0u64;
    let mut expected_flushes = false;
    for i in 0..items {
        let mut owed = OwedCore {
            barrier: None,
            nested: StackVec::new(),
            deletions: (),
        };
        if kani::any() {
            let b = KBarrier {
                mount: 0,
                dir: 0,
                opened: i as u8,
                sync_fs: mount_sync_fs[0],
                sync_dir: mount_sync_dir[0],
            };
            expected_flushes |= b.flushes();
            owed.barrier = Some(b);
        }
        if kani::any() {
            let b = KBarrier {
                mount: 1,
                dir: 0,
                opened: i as u8,
                sync_fs: mount_sync_fs[1],
                sync_dir: mount_sync_dir[1],
            };
            expected_flushes |= b.flushes();
            owed.nested.push(b);
        }
        let copied: u64 = kani::any();
        kani::assume(copied <= 4);
        total_bytes = total_bytes.saturating_add(copied);
        batch.add(i as u8, owed, copied);
    }

    assert_eq!(batch.any_flushes(), expected_flushes);

    let item_limit: usize = kani::any();
    let byte_limit: u64 = kani::any();
    let age_limit: u64 = kani::any();
    let elapsed_secs: u64 = kani::any();
    kani::assume(item_limit >= 1 && item_limit <= 4);
    kani::assume(byte_limit >= 1 && byte_limit <= 12);
    kani::assume(age_limit >= 1 && age_limit <= 10);
    kani::assume(elapsed_secs <= 10);

    let limits = Limits {
        items: item_limit,
        bytes: byte_limit,
        age: Duration::from_secs(age_limit),
    };
    let expected_due =
        !has_key || items >= item_limit || total_bytes >= byte_limit || elapsed_secs >= age_limit;
    assert_eq!(
        batch.due_with(limits, Duration::from_secs(elapsed_secs)),
        expected_due
    );
}

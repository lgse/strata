---
name: kani-proofs
description: >
  Run Strata's Kani/CBMC symbolic formal verification proofs (gated under
  `#[cfg(kani)]`) when changing formally verified filesystem operations or
  adding new proof harnesses.
---

# Running Kani proofs

Strata uses Kani (CBMC) for bounded symbolic verification of safety-critical
filesystem protocols. Proof modules are gated behind `#[cfg(kani)]` so normal
workspace builds and tests require no extra toolchain.

## Prerequisites

Check whether Kani is installed:

```bash
cargo kani --version
```

If missing, install and run one-time setup (downloads Kani's pinned nightly
toolchain and CBMC into `~/.kani/`):

```bash
cargo install --locked kani-verifier
cargo kani setup
```

## Running proofs

Run all harnesses for `strata-fs` with **bounded** parallelism (never pass bare
`-j`: each CBMC solver can consume several GiB of RAM, so spawning a solver per
CPU core across dozens of harnesses will exhaust system memory and thrash swap;
use `-j 4` on 64 GiB+ hosts or `-j 2` on smaller hosts / when running alongside
other heavy tasks):

```bash
cargo kani -p strata-fs --lib -j 4 --output-format terse
```

Run a single harness while iterating:

```bash
cargo kani -p strata-fs --lib --harness <harness_name> --output-format terse
```

Compile-check proof harnesses without running CBMC:

```bash
cargo kani -p strata-fs --lib --only-codegen
```

## Shared model

- **`local_operations::kani_model`**
  (`crates/strata-fs/src/adapters/local_operations/kani_model.rs` and
  `kani_model/{profile,state,fs}.rs`): reusable flat scalar-slot symbolic
  filesystem model implementing `PlacementFs` and `AsideFs` with mount-quirk
  profiles, adversary fault injection, and pluggable `StepObserver` invariant
  hooks.

## Current verified modules

Placement module hub (`placement::*`):
`crates/strata-fs/src/adapters/local_operations/placement/kani_proofs.rs`.

- **`placement::place`** (`placement.rs`, `placement/rungs.rs`, `placement/ops.rs`):
  - Proofs: `placement/kani_proofs/place.rs`
  - Harnesses (`placement::kani_proofs::place::*`):
    `kani_verify_symlink_placement`,
    `kani_verify_hardlinked_source_placement`, `kani_verify_file_placement`,
    `kani_verify_directory_placement`,
    `kani_verify_preexisting_target_preserved`,
    `kani_verify_directory_into_itself`.
- **`placement::mount`** (`placement/mount.rs`, `adapters/volume/mount_capabilities.rs`):
  - Proofs: `placement/kani_proofs/mount.rs`
  - Harnesses (`placement::kani_proofs::mount::*`):
    `kani_verify_probe_safety_and_cleanup`,
    `kani_verify_probe_file_race_safety`,
    `kani_verify_probe_folder_race_safety`,
    `kani_verify_probe_file_fault_safety`,
    `kani_verify_probe_folder_fault_safety`,
    `kani_verify_probe_stat_failure_cleanup`,
    `kani_verify_can_set_aside_soundness`,
    `kani_verify_mount_helpers_soundness`.
- **`placement::aside`** (`placement/aside.rs`, `placement.rs`):
  - Proofs: `placement/kani_proofs/aside.rs`
  - Harnesses (`placement::kani_proofs::aside::*`):
    `kani_verify_set_aside_conservation_and_stranding`,
    `kani_verify_put_back_preserves_arrivals`,
    `kani_verify_put_back_rejects_mutated_aside`,
    `kani_verify_with_owner_write_restores_mode`.
- **`placement::exchange`** (`placement/exchange.rs`):
  - Proofs: `placement/kani_proofs/exchange.rs`
  - Harnesses (`placement::kani_proofs::exchange::*`):
    `kani_verify_exchange_through_conservation_and_rollback`,
    `kani_verify_exchange_lost_reply`,
    `kani_verify_displacement_without_trash`.
- **`placement::rename`** (`placement/rename.rs`):
  - Proofs: `placement/kani_proofs/rename.rs`
  - Harnesses (`placement::kani_proofs::rename::*`):
    `kani_verify_rename_in_place_conservation_and_stranding`,
    `kani_verify_rename_in_place_rollback_faults`,
    `kani_verify_rename_in_place_fallback_outcomes`,
    `kani_verify_rename_in_place_locked_dir`,
    `kani_verify_rename_in_place_direct_lost_reply`,
    `kani_verify_direct_lost_reply_lookalike_and_alias_io`,
    `kani_verify_alias_of_never_clobbers_distinct_or_hardlink`,
    `kani_verify_rename_in_place_preserves_distinct_or_hardlink`.
- **`copy_engine::barrier`** (`copy_engine/barrier.rs`):
  - Proofs: `copy_engine/barrier/kani_proofs.rs`
  - Harnesses (`copy_engine::barrier::kani_proofs::*`):
    `kani_verify_plan_matrix_and_reach_ordering`,
    `kani_verify_reach_error_short_circuit`,
    `kani_verify_open_barrier_fd_target_and_fallbacks`.
- **`owed`** (`owed.rs`):
  - Proofs: `owed/kani_proofs.rs`
  - Harnesses (`owed::kani_proofs::*`):
    `kani_verify_batch_top_level_durability_dominance`,
    `kani_verify_batch_nested_durability_dominance`,
    `kani_verify_batch_close_flush_before_delete_and_stop_on_error`,
    `kani_verify_batch_due_and_any_flushes`.
- **`services::item_identity`** (`crates/strata-fs/src/services/item_identity.rs`):
  - Proofs: `crates/strata-fs/src/services/item_identity/kani_proofs.rs`
  - Harnesses (`services::item_identity::kani_proofs::*`):
    `kani_verify_item_identity_symmetry_and_reflexivity`,
    `kani_verify_item_identity_conservative_monotonicity`,
    `kani_verify_item_identity_zero_birth_normalization`,
    `kani_verify_item_identity_renewed_made_up_births_replacement`.
- **`native_fs`** (`native_fs.rs`):
  - Proofs: `native_fs/kani_proofs.rs`
  - Harnesses (`native_fs::kani_proofs::*`):
    `kani_verify_native_fs_monotonicity_and_zero_birth`,
    `kani_verify_native_fs_made_up_births_replacement_rejected`,
    `kani_verify_native_fs_birth_reset_folder_no_wildcard`.
- **`copy_engine::manifest`** (`copy_engine/manifest.rs`):
  - Proofs: `copy_engine/manifest/kani_proofs.rs`
  - Harnesses (`copy_engine::manifest::kani_proofs::*`):
    `kani_verify_manifest_ownership_unchanged_and_holds`,
    `kani_verify_manifest_source_snapshot_holds_scalars`,
    `kani_verify_manifest_source_snapshot_hardlink_interleavings`,
    `kani_verify_manifest_unsettled_clock_skew_and_window`.
- **`deferred_close`** (`deferred_close.rs`):
  - Proofs: `deferred_close/kani_proofs.rs`
  - Harnesses (`deferred_close::kani_proofs::*`):
    `kani_verify_wait_pause_single_step_bounds`,
    `kani_verify_wait_pause_loop_and_backwards_clock`,
    `kani_verify_retry_folder_rename_gating_and_termination`.
- **`leftovers`** (`leftovers.rs`):
  - Proofs: `leftovers/kani_proofs.rs`
  - Harnesses (`leftovers::kani_proofs::*`):
    `kani_verify_held_only_classification`,
    `kani_verify_remove_folder_safety_and_termination`,
    `kani_verify_remove_held_folder_swap_guard`,
    `kani_verify_put_item_file_free_target`,
    `kani_verify_put_item_file_preexisting_target`,
    `kani_verify_put_item_dir_and_symlink_conservation`,
    `kani_verify_put_item_same_inode_renewed_and_made_up_births`,
    `kani_verify_put_item_same_inode_stale_cache`,
    `kani_verify_put_item_same_inode_genuine_hardlink`,
    `kani_verify_recovery_cancel_accounting`,
    `kani_verify_sweep_probes_rejects_non_probes`,
    `kani_verify_sweep_probes_safety_and_aging`.

## Interpreting results

- Every harness must finish with `VERIFICATION:- SUCCESSFUL` and `0` failed
  checks (including unwinding assertions).
- On failure, rerun the failing harness without `--output-format terse` (or with
  `-Z concrete-playback --concrete-playback=print`) to inspect the failing check
  and counterexample.
- When adding a new crate with `#[cfg(kani)]`, emit
  `println!("cargo::rustc-check-cfg=cfg(kani)");` in its `build.rs` so normal
  Clippy runs do not warn on `unexpected_cfgs`.

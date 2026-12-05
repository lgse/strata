// SPDX-License-Identifier: MIT

//! Symbolic bounded model-checking proof hub for `placement`.
//!
//! Each protocol under `placement` keeps its harnesses in a dedicated submodule
//! reusing [`crate::adapters::local_operations::kani_model`].

mod aside;
mod exchange;
mod mount;
mod place;
mod rename;

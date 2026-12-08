// SPDX-License-Identifier: MIT

//! Directory & item annotations subsystem (`api_version = 2`, `PluginKind::Annotations`).

pub(crate) mod cache;
pub(crate) mod compose;
pub(crate) mod git_scope;
pub(crate) mod probe;
pub(crate) mod ui;
pub(crate) mod worker;

#[cfg(test)]
mod tests;

pub(crate) use cache::AnnotationStore;
#[cfg(test)]
pub(crate) use compose::plugin_column_id;
pub(crate) use compose::{ComposedColumn, ComposedDirectoryAnnotation};
pub(crate) use worker::{
    ActiveJobCancel, AnnotatorCmd, AnnotatorEvent, AnnotatorInit, build_annotation_manager,
    spawn_annotator,
};

// SPDX-License-Identifier: MIT

//! A text field's suggestions: the model its host answers, and the list hung from the field.

mod data;
mod list;
mod model;

pub use data::{Candidate, CompletionQuery, Completions};
pub(crate) use list::pressed_inside;
pub use list::{SuggestionList, option_key};
#[cfg(test)]
pub(crate) use model::longest_common_prefix;
pub use model::{Command, Completion, Out};

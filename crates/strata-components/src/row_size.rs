// SPDX-License-Identifier: MIT

use std::rc::Rc;

use strata_kit::look::Look;

pub(crate) type SizeFn<S> = Rc<dyn Fn(&S, &Look) -> f32>;

/// A row's height without its gaps and its icon's side, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RowSize {
    pub height: f32,
    pub icon: f32,
}

/// The host's row sizes; the view's own apply where it gave none.
pub(crate) struct RowSizing<S> {
    pub height: Option<SizeFn<S>>,
    pub icon: Option<SizeFn<S>>,
}

impl<S> RowSizing<S> {
    pub fn resolve(&self, s: &S, look: &Look, default: RowSize) -> RowSize {
        let read = |f: &Option<SizeFn<S>>, or: f32| f.as_ref().map_or(or, |f| f(s, look));
        RowSize {
            height: read(&self.height, default.height),
            icon: read(&self.icon, default.icon),
        }
    }
}

impl<S> Default for RowSizing<S> {
    fn default() -> Self {
        Self {
            height: None,
            icon: None,
        }
    }
}

impl<S> Clone for RowSizing<S> {
    fn clone(&self) -> Self {
        Self {
            height: self.height.clone(),
            icon: self.icon.clone(),
        }
    }
}

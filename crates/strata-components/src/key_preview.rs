// SPDX-License-Identifier: MIT

//! View-scoped hook attaching a host's `El::on_key_preview` handler to modal surfaces.
//!
//! Rune's key preview stops at active modal boundaries, so a root-level preview cannot intercept
//! keys while a modal is open. Wrapping a view pass in [`with_modal_key_preview`] lets modal
//! components attach the host's preview handler without threading callbacks through every builder.

use std::{cell::RefCell, rc::Rc};

use rune::{El, KeyEvent, Tx};

type PreviewAttach = Rc<dyn Fn(El) -> El>;

thread_local! {
    static MODAL_KEY_PREVIEW: RefCell<Option<PreviewAttach>> = const { RefCell::new(None) };
}

struct RestoreGuard(Option<PreviewAttach>);

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        MODAL_KEY_PREVIEW.with(|slot| {
            let _ = slot.replace(previous);
        });
    }
}

/// Runs `build` with `preview` registered as the key-preview handler for any modal root built
/// during the call, restoring the previous hook when `build` finishes or unwinds.
pub fn with_modal_key_preview<S: 'static, R>(
    preview: fn(&mut S, &KeyEvent, &mut Tx) -> bool,
    build: impl FnOnce() -> R,
) -> R {
    let previous = MODAL_KEY_PREVIEW
        .with(|slot| slot.replace(Some(Rc::new(move |el: El| el.on_key_preview(preview)))));
    let _guard = RestoreGuard(previous);
    build()
}

/// Attaches the active host modal key-preview handler, if any, to `el`.
pub fn attach_modal_key_preview(el: El) -> El {
    MODAL_KEY_PREVIEW.with(|slot| match slot.borrow().as_ref() {
        Some(attach) => attach(el),
        None => el,
    })
}

#[cfg(test)]
mod tests;

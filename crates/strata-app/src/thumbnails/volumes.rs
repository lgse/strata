// SPDX-License-Identifier: MIT

//! Thumbnails of files on a volume encrypted apart from the home directory leave every
//! window's memory when the volume is locked or unmounted.

use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use rune::Tx;
use strata_components::contract::ThumbKey;
use strata_fs::adapters::private_volumes;

use crate::{
    App,
    slots::{Later, WeakLater},
};

#[derive(Default)]
struct Followed {
    shown: RefCell<HashMap<PathBuf, HashSet<ThumbKey>>>,
    windows: RefCell<Vec<WeakLater<App>>>,
    watch: OnceCell<private_volumes::Subscription>,
}

thread_local! {
    static FOLLOWED: Followed = Followed::default();
}

pub(super) fn note(path: &Path, key: ThumbKey) {
    let Some(root) = private_volumes::root_for(path) else {
        return;
    };
    FOLLOWED.with(|followed| {
        followed
            .shown
            .borrow_mut()
            .entry(root)
            .or_default()
            .insert(key);
    });
}

pub(crate) fn watch(later: &Later<App>) {
    FOLLOWED.with(|followed| {
        let mut windows = followed.windows.borrow_mut();
        windows.retain(WeakLater::is_live);
        windows.push(later.downgrade());
        followed.watch.get_or_init(|| {
            private_volumes::subscribe(|| {
                glib::MainContext::default().invoke(forget_gone);
            })
        });
    });
}

fn forget_gone() {
    let mounted = private_volumes::roots();
    let (keys, windows) = FOLLOWED.with(|followed| {
        let mut shown = followed.shown.borrow_mut();
        let gone: Vec<PathBuf> = shown
            .keys()
            .filter(|root| !mounted.contains(root))
            .cloned()
            .collect();
        let keys: Vec<ThumbKey> = gone
            .iter()
            .filter_map(|root| shown.remove(root))
            .flatten()
            .collect();
        let windows: Vec<Later<App>> = followed
            .windows
            .borrow()
            .iter()
            .filter_map(WeakLater::upgrade)
            .collect();
        (keys, windows)
    });
    // Told even with nothing to forget: Settings offers its clean-up only while a volume is
    // unlocked, and is drawn again by this.
    for later in windows {
        let keys = keys.clone();
        later.then(move |app: &mut App, _: &mut Tx| {
            let store = app.window.thumbnails_mut();
            for key in keys {
                store.forget(key);
            }
            true
        });
    }
    crate::host::queues::wake_pending();
}

#[cfg(test)]
mod tests;

// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use futures_lite::future::block_on;

use crate::model::{ActionDefinition, ActionInput, MenuPlacement};

use super::*;

fn def(id: &str, name: &str, enabled: bool, top: bool) -> ActionDefinition {
    let menu = if top { "top" } else { "submenu" };
    ActionDefinition::parse(&format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\nenabled = {enabled}\nmenu = \"{menu}\"\n[when]\nextensions = [\"png\"]\n[run]\nruntime = \"command\"\nprogram = \"true\"\nargs = [\"{{paths}}\"]\n"
    )).expect("ok")
}

fn h_from(d: &ActionDefinition) -> Rc<ActionHandle> {
    let avail = ActionAvailability::Available(ActionProgram::Command {
        program: OsString::from("/usr/bin/true"),
        arguments: vec![],
    });
    Rc::new(ActionHandle {
        definition: d.clone(),
        directory: PathBuf::from("/tmp/actions").join(&d.id),
        availability: avail,
    })
}

fn h(id: &str, name: &str, enabled: bool, top: bool) -> Rc<ActionHandle> {
    h_from(&def(id, name, enabled, top))
}

fn unavail(id: &str) -> Rc<ActionHandle> {
    let mut a = (*h(id, id, true, true)).clone();
    a.availability = ActionAvailability::Unavailable {
        reason: "missing".into(),
    };
    Rc::new(a)
}

#[test]
fn catalog_matches_numbers_and_indexes_runnable_actions() {
    let png = [ActionInput::file("a.png", Some("image/png"))];
    let txt = [ActionInput::file("a.txt", None)];
    let mut list = vec![
        h("sub", "alpha", true, false),
        h("top-z", "Zebra", true, true),
        h("top-a", "Apple", true, true),
        h("off", "Off", false, true),
        unavail("broken"),
    ];
    list.extend((0..9).map(|i| h(&format!("m{i}"), &format!("M{i}"), true, false)));
    let cat = ActionCatalog::new(list, vec![]);
    let m: Vec<_> = cat
        .matches(&png)
        .into_iter()
        .take(3)
        .map(|a| (a.action.name().to_owned(), a.placement))
        .collect();
    assert_eq!(
        m,
        [
            ("alpha".into(), MenuPlacement::Submenu),
            ("Apple".into(), MenuPlacement::Top),
            ("broken".into(), MenuPlacement::Top)
        ]
    );
    assert!(cat.matches(&txt).is_empty() && cat.matches(&[]).is_empty());

    let exp: Vec<String> = ["top-a", "top-z", "sub"]
        .into_iter()
        .map(Into::into)
        .chain((0..7).map(|i| format!("m{i}")))
        .collect();
    let num: Vec<_> = cat
        .numbered(&png)
        .into_iter()
        .map(|a| a.id().to_owned())
        .collect();
    assert_eq!(num, exp);
    assert!(cat.numbered(&txt).is_empty());

    let listed = ActionCatalog::new(
        vec![
            h("off", "Off", false, true),
            unavail("broken"),
            h("zebra", "Zebra", true, false),
        ],
        vec![],
    );
    assert!(
        listed.listed(0, &png).is_none()
            && listed.listed(1, &png).is_none()
            && listed.listed(2, &txt).is_none()
    );
    assert_eq!(
        listed.listed(2, &png).map(|a| a.id().to_owned()).as_deref(),
        Some("zebra")
    );
}

struct FakeStore {
    stored: Mutex<StoredActions>,
    counts: [AtomicUsize; 4],
    fail_write: AtomicBool,
    stalled: Mutex<Option<crate::test_support::Gate>>,
}

impl FakeStore {
    fn new(actions: Vec<Rc<ActionHandle>>) -> Arc<Self> {
        let actions = actions.iter().map(|a| (**a).clone()).collect();
        Arc::new(Self {
            stored: Mutex::new(StoredActions {
                actions,
                failures: vec![],
            }),
            counts: Default::default(),
            fail_write: AtomicBool::new(false),
            stalled: Mutex::new(None),
        })
    }
    fn stall(&self) -> crate::test_support::Gate {
        let g = crate::test_support::Gate::default();
        self.stalled.lock().expect("ok").replace(g.clone());
        g
    }
    fn gate(&self) {
        if let Some(g) = self.stalled.lock().expect("ok").clone() {
            g.racer()();
        }
    }
    fn set(&self, actions: Vec<Rc<ActionHandle>>) {
        self.stored.lock().expect("ok").actions = actions.iter().map(|a| (**a).clone()).collect();
    }
}

impl ActionStore for FakeStore {
    fn load(&self) -> StoredActions {
        self.stored.lock().expect("ok").clone()
    }
    fn locate(&self, s: StoredActions) -> StoredActions {
        self.gate();
        s
    }
    fn definition(&self, id: &str) -> Result<ActionDefinition, ActionStoreError> {
        self.load()
            .get(id)
            .map(|a| a.definition.clone())
            .ok_or_else(|| ActionStoreError::NotFound(id.into()))
    }
    fn read(&self, id: &str) -> Result<ActionWriteRequest, ActionStoreError> {
        Ok(ActionWriteRequest {
            definition: self.definition(id)?,
            script: None,
        })
    }
    fn create(&self, req: &ActionWriteRequest) -> Result<(), ActionStoreError> {
        if self
            .load()
            .actions
            .iter()
            .any(|a| a.id() == req.definition.id)
        {
            return Err(ActionStoreError::AlreadyExists(req.definition.id.clone()));
        }
        self.write(req)
    }
    fn write(&self, req: &ActionWriteRequest) -> Result<(), ActionStoreError> {
        self.counts[0].fetch_add(1, Ordering::SeqCst);
        if self.fail_write.load(Ordering::SeqCst) {
            return Err(ActionStoreError::Io("refused".into()));
        }
        let mut s = self.stored.lock().expect("ok");
        s.actions.retain(|a| a.id() != req.definition.id);
        s.actions.push((*h_from(&req.definition)).clone());
        Ok(())
    }
    fn delete(&self, id: &str) -> Result<(), ActionStoreError> {
        self.counts[1].fetch_add(1, Ordering::SeqCst);
        self.stored
            .lock()
            .expect("ok")
            .actions
            .retain(|a| a.id() != id);
        Ok(())
    }
    fn read_import(&self, _: &Path) -> Result<ActionWriteRequest, ActionStoreError> {
        self.gate();
        Ok(ActionWriteRequest {
            definition: def("imported", "Imported", false, true),
            script: None,
        })
    }
    fn import(&self, req: ActionWriteRequest) -> Result<String, ActionStoreError> {
        self.counts[2].fetch_add(1, Ordering::SeqCst);
        let id = req.definition.id.clone();
        self.create(&req)?;
        Ok(id)
    }
    fn export(&self, req: &ActionWriteRequest, dest: &Path) -> Result<PathBuf, ActionStoreError> {
        self.gate();
        self.counts[3].fetch_add(1, Ordering::SeqCst);
        Ok(dest.join(&req.definition.id))
    }
}

fn ids(c: &ActionCatalog) -> Vec<&str> {
    c.actions().iter().map(|a| a.id()).collect()
}

#[test]
fn registry_caching_ordering_crud_errors_and_nonblocking_mounts() {
    let store = FakeStore::new(vec![h("a1", "One", true, true)]);
    let reg = ActionRegistry::new(store.clone());
    assert!(reg.catalog().actions().is_empty());
    let first = block_on(reg.reload());
    assert!(Rc::ptr_eq(&first, &reg.catalog()));
    let notes = Rc::new(Cell::new(0));
    let c = notes.clone();
    let _obs = reg.observe(Rc::new(move || c.set(c.get() + 1)));
    assert!(Rc::ptr_eq(&first, &block_on(reg.reload())) && notes.get() == 0);
    store.set(vec![h("a2", "Two", true, true)]);
    assert_eq!(ids(&block_on(reg.reload())), ["a2"]);
    assert_eq!(notes.get(), 1);

    // Older reload never replaces a newer catalog.
    let older = reg.reload();
    let st = store.clone();
    drop(crate::storage::writer::run(move || {
        st.set(vec![h("new", "New", true, true)])
    }));
    let newer = reg.reload();
    assert_eq!(ids(&block_on(newer)), ["new"]);
    assert_eq!(ids(&block_on(older)), ["new"]);

    let req = |id: &str| ActionWriteRequest {
        definition: def(id, "Act", true, true),
        script: None,
    };
    block_on(reg.write(req("w1"))).expect("ok");
    assert_eq!(
        block_on(reg.export("w1".into(), "/tmp/d".into())).expect("ok"),
        PathBuf::from("/tmp/d/w1")
    );
    block_on(reg.delete("w1".into())).expect("ok");
    assert!(reg.catalog().get("w1").is_none());
    assert_eq!(
        block_on(reg.import("/tmp/s".into())).expect("ok"),
        "imported"
    );
    let counts: Vec<_> = store
        .counts
        .iter()
        .map(|c| c.load(Ordering::SeqCst))
        .collect();
    assert_eq!(counts, [2, 1, 1, 1]);
    store.fail_write.store(true, Ordering::SeqCst);
    assert!(block_on(reg.write(req("bad"))).is_err() && reg.catalog().get("bad").is_none());
    store.fail_write.store(false, Ordering::SeqCst);

    // Slow locate/import/export never blocks the settings writer.
    fn drive<F: Future>(fut: F, gate: &crate::test_support::Gate) -> F::Output {
        let mut fut = Box::pin(fut);
        let dl = Instant::now() + Duration::from_secs(5);
        while !gate.reached() {
            assert!(Instant::now() < dl);
            assert!(block_on(futures_lite::future::poll_once(fut.as_mut())).is_none());
            std::thread::sleep(Duration::from_millis(2));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        drop(crate::storage::writer::run(move || tx.send(()).ok()));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        gate.release();
        block_on(fut)
    }
    store.set(vec![h("a1", "One", true, true)]);
    let g = store.stall();
    assert_eq!(ids(&drive(reg.reload(), &g)), ["a1"]);
    let g = store.stall();
    assert_eq!(
        drive(reg.import("/mnt/s/in".into()), &g).expect("ok"),
        "imported"
    );
    let g = store.stall();
    assert_eq!(
        drive(reg.export("a1".into(), "/mnt/s".into()), &g).expect("ok"),
        PathBuf::from("/mnt/s/a1")
    );
}

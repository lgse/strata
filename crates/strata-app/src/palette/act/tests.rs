// SPDX-License-Identifier: MIT

use std::{cell::RefCell, path::Path, rc::Rc};

use strata_components::preview_drawer::PreviewTarget;
use strata_core::model::Location;
use strata_fs::services::{
    LoadHandle, Preview, PreviewContent, PreviewEvent, PreviewProvider, PreviewRequest,
};
use strata_plugin_ir::{SearchResult, SearchTarget};

use crate::test_support::{
    PATIENCE, fixture,
    view::{hosted_in, idle},
};

const MODULE: &str = "palette::act::tests";

type Asked = (PreviewRequest, Rc<dyn Fn(PreviewEvent)>);

#[derive(Clone, Default)]
struct Pending(Rc<RefCell<Vec<Asked>>>);

impl PreviewProvider for Pending {
    fn load(&self, request: PreviewRequest, emit: Rc<dyn Fn(PreviewEvent)>) -> LoadHandle {
        self.0.borrow_mut().push((request, emit));
        LoadHandle::new(|| {})
    }
}

impl Pending {
    fn count(&self) -> usize {
        self.0.borrow().len()
    }

    fn answer_text(&self, index: usize, content: &str) {
        let (request, emit) = {
            let inner = self.0.borrow();
            (inner[index].0.clone(), inner[index].1.clone())
        };
        emit(PreviewEvent::Ready(Preview {
            request_id: request.id,
            entry: request.entry.clone(),
            content_type: "text/plain".to_owned(),
            content: PreviewContent::Text {
                content: content.to_owned(),
                truncated: false,
            },
        }));
    }
}

fn result(path: &Path, target: Option<SearchTarget>) -> SearchResult {
    SearchResult {
        path: path.to_string_lossy().into_owned(),
        location: None,
        target,
        snippet: None,
        is_directory: false,
    }
}

#[test]
fn open_provider_target_waits_clears_on_file_switch_and_is_applied_once() {
    let name = "open_provider_target_waits_clears_on_file_switch_and_is_applied_once";
    hosted_in(MODULE, "columns", name, |mut h| {
        let folder = fixture();
        let readme = folder.path().join("readme.md");
        let todo = folder.path().join("todo.txt");
        std::fs::write(&readme, "one\ntwo\nthree\nfour\n").unwrap();
        h.app().open(Location::local(folder.path()));
        assert!(h.run_until(PATIENCE, |h| h.app().browser().active_depth().is_some()));
        idle(&mut h);

        let provider = Pending::default();
        let installed = provider.clone();
        h.runtime().update(move |app, _| {
            crate::preview::set_provider_for_test(app, Rc::new(installed));
        });
        idle(&mut h);

        let target = PreviewTarget::Line {
            line: 3,
            column: Some(1),
        };
        let hit = result(
            &readme,
            Some(SearchTarget::Line {
                line: 3,
                column: Some(1),
            }),
        );
        let opened = hit.clone();
        h.runtime().update(move |app, tx| {
            super::open_provider(app, &opened, tx);
        });
        idle(&mut h);
        assert_eq!(provider.count(), 1);
        assert_eq!(
            crate::preview::pending_target_for_test(h.app()),
            Some(target)
        );

        // Switching files drops the waiting target for the old file.
        let todo_loc = Location::local(todo);
        h.runtime().update(move |app, tx| {
            crate::preview::show_search_file(app, todo_loc, "todo.txt".into(), tx);
        });
        idle(&mut h);
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);
        assert_eq!(provider.count(), 2);
        provider.answer_text(1, "alpha\nbeta\ngamma\n");
        idle(&mut h);
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);

        // Opening the result again waits, then consumes the target once the viewer is ready.
        let opened = hit.clone();
        h.runtime().update(move |app, tx| {
            super::open_provider(app, &opened, tx);
        });
        idle(&mut h);
        assert_eq!(provider.count(), 3);
        assert_eq!(
            crate::preview::pending_target_for_test(h.app()),
            Some(target)
        );
        provider.answer_text(2, "one\ntwo\nthree\nfour\n");
        idle(&mut h);
        assert_eq!(
            h.runtime().selected_text().as_deref(),
            Some("three"),
            "the preview selects the target line"
        );
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);

        // A later reload of the same file does not get the old target again.
        let entry = crate::preview::current_entry_for_test(h.app()).unwrap();
        h.runtime().update(move |app, _| {
            crate::preview::reload_keeping_view_for_test(app, entry);
        });
        idle(&mut h);
        assert_eq!(provider.count(), 4);
        assert_eq!(crate::preview::pending_target_for_test(h.app()), None);
    });
}

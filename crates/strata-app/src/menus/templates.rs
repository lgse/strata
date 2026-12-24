// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::PathBuf};

use rune::Tx;
use strata_components::context_menu::{Item, MenuModel, Section};
use strata_core::i18n::tr;
use strata_desktop::services::templates::Template;
use strata_kit::icons::IconName;

use super::{BLANK_FILE, NEW_FILE, NEW_FILE_FROM};
use crate::App;

const ACTION_PREFIX: &str = "new-from-template:";

#[derive(Default)]
pub(crate) struct OpenTemplates {
    actions: HashMap<String, PathBuf>,
}

impl OpenTemplates {
    /// Turns the menu's `New File` into a submenu of `Blank` and the templates, when there are any.
    pub(super) fn splice(&mut self, model: &mut MenuModel, templates: &[Template]) {
        self.actions.clear();
        if templates.is_empty() {
            return;
        }
        let Some(new_file) = model
            .sections
            .iter_mut()
            .flat_map(|section| section.items.iter_mut())
            .find(|item| &*item.action == NEW_FILE.id)
        else {
            return;
        };
        let blank = Item::new(BLANK_FILE.id, tr(BLANK_FILE.label)).icon(BLANK_FILE.icon);
        let copies: Vec<_> = templates.iter().map(|t| self.item(t)).collect();
        *new_file = Item::submenu(
            NEW_FILE_FROM.id,
            tr(NEW_FILE_FROM.label),
            [Section::new([blank]), Section::new(copies)],
        )
        .icon(NEW_FILE_FROM.icon);
    }

    fn item(&mut self, template: &Template) -> Item {
        let id = format!("{ACTION_PREFIX}{}", self.actions.len());
        self.actions.insert(id.clone(), template.path.clone());
        Item::new(id, template.label.clone()).icon(IconName::File)
    }

    fn take(&mut self, action: &str) -> Option<PathBuf> {
        let template = self.actions.remove(action);
        self.actions.clear();
        template
    }
}

pub(super) fn is_action(action: &str) -> bool {
    action.starts_with(ACTION_PREFIX)
}

pub(super) fn activate(app: &mut App, action: &str, tx: &mut Tx) {
    if let Some(template) = app.menu.templates.take(action) {
        let depth = app.menu.depth();
        crate::new_item::begin_template(app, depth, template, tx);
    }
}

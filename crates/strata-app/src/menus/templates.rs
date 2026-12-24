// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::PathBuf};

use rune::Tx;
use strata_components::context_menu::{Item, MenuModel, Section};
use strata_core::i18n::tr;
use strata_desktop::services::templates::TemplateNode;
use strata_kit::icons::IconName;

use super::{NEW_DOCUMENT, NEW_FILE};
use crate::App;

const ACTION_PREFIX: &str = "new-document:";
const FOLDER_PREFIX: &str = "new-document-folder:";

/// The open menu's `New Document` templates, by the action that creates a copy of each.
#[derive(Default)]
pub(crate) struct OpenTemplates {
    actions: HashMap<String, PathBuf>,
    folders: usize,
}

impl OpenTemplates {
    /// Puts `New Document` after `New File` when the menu offers New File and templates exist.
    pub(super) fn splice(&mut self, model: &mut MenuModel, templates: &[TemplateNode]) {
        self.actions.clear();
        self.folders = 0;
        if templates.is_empty() {
            return;
        }
        let Some((section, index)) = model.sections.iter_mut().find_map(|section| {
            let index = section
                .items
                .iter()
                .position(|item| &*item.action == NEW_FILE.id)?;
            Some((section, index))
        }) else {
            return;
        };
        let items = self.items(templates);
        let submenu = Item::submenu(
            NEW_DOCUMENT.id,
            tr(NEW_DOCUMENT.label),
            [Section::new(items)],
        )
        .icon(NEW_DOCUMENT.icon);
        section.items.insert(index + 1, submenu);
    }

    fn items(&mut self, nodes: &[TemplateNode]) -> Vec<Item> {
        nodes.iter().map(|node| self.item(node)).collect()
    }

    fn item(&mut self, node: &TemplateNode) -> Item {
        match node {
            TemplateNode::File { path, label } => {
                let id = format!("{ACTION_PREFIX}{}", self.actions.len());
                self.actions.insert(id.clone(), path.clone());
                Item::new(id, label.clone()).icon(IconName::File)
            }
            TemplateNode::Folder { label, children } => {
                self.folders += 1;
                let id = format!("{FOLDER_PREFIX}{}", self.folders);
                let children = self.items(children);
                Item::submenu(id, label.clone(), [Section::new(children)]).icon(IconName::Folder)
            }
        }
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

/// Creates a copy of the chosen template in the menu's folder and opens its name for editing.
pub(super) fn activate(app: &mut App, action: &str, tx: &mut Tx) {
    if let Some(template) = app.menu.templates.take(action) {
        let depth = app.menu.depth();
        crate::new_item::begin_template(app, depth, template, tx);
    }
}

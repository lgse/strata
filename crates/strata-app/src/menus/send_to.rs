// SPDX-License-Identifier: MIT

use std::{collections::HashMap, path::PathBuf};

use strata_components::context_menu::{Item, MenuModel, Section};
use strata_core::{i18n::tr, model::Location};
use strata_desktop::settings::Preferences;
use strata_kit::icons::IconName;

use super::{COPY_TO, SEND_TO};
use crate::{
    App,
    removable::{self, RemovableDestination},
};

const ACTION_PREFIX: &str = "send-to:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SendToAction {
    DriveRoot {
        device_id: String,
    },
    Recent {
        device_id: String,
        relative: PathBuf,
    },
    ChooseFolder {
        device_id: String,
    },
}

/// Tracks the open context menu's `Send to…` removable-drive and provider destinations.
#[derive(Default)]
pub(crate) struct OpenSendTo {
    sources: Option<Vec<Location>>,
    devices: Vec<Item>,
    providers: Vec<Item>,
    actions: HashMap<String, SendToAction>,
}

impl OpenSendTo {
    pub(super) fn clear(&mut self) {
        self.sources = None;
        self.devices.clear();
        self.providers.clear();
        self.actions.clear();
    }

    pub(super) fn is_active(&self) -> bool {
        self.sources.is_some()
    }

    pub(super) fn begin(
        &mut self,
        sources: Option<Vec<Location>>,
        providers: Vec<Item>,
        preferences: &Preferences,
    ) {
        self.clear();
        let Some(sources) = sources.filter(|items| !items.is_empty()) else {
            return;
        };
        let (devices, actions) = build_device_items(preferences);
        self.sources = Some(sources);
        self.devices = devices;
        self.providers = providers;
        self.actions = actions;
    }

    pub(super) fn refresh_devices(&mut self, preferences: &Preferences) -> bool {
        if !self.is_active() {
            return false;
        }
        let (devices, actions) = build_device_items(preferences);
        self.actions = actions;
        if self.devices == devices {
            return false;
        }
        self.devices = devices;
        true
    }

    pub(crate) fn apply_providers(&mut self, model: &mut MenuModel, providers: Vec<Item>) {
        if self.is_active() {
            self.providers = providers;
            self.splice(model);
        }
    }

    pub(super) fn splice(&self, model: &mut MenuModel) {
        let Some(section) = model
            .sections
            .iter_mut()
            .find(|section| section.items.iter().any(|item| &*item.action == COPY_TO.id))
        else {
            return;
        };
        section.items.retain(|item| &*item.action != SEND_TO.id);
        if !self.is_active() {
            return;
        }
        let mut sections = Vec::new();
        if !self.devices.is_empty() {
            sections.push(Section::new(self.devices.clone()));
        }
        if !self.providers.is_empty() {
            sections.push(Section::new(self.providers.clone()));
        }
        if !sections.is_empty() {
            section
                .items
                .push(Item::submenu(SEND_TO.id, tr(SEND_TO.label), sections).icon(SEND_TO.icon));
        }
    }

    fn take_activation(&mut self, action: &str) -> Option<(SendToAction, Vec<Location>)> {
        let chosen = self.actions.get(action).cloned()?;
        let sources = self.sources.clone()?;
        self.clear();
        Some((chosen, sources))
    }
}

pub(super) fn is_action(action: &str) -> bool {
    action.starts_with(ACTION_PREFIX)
}

pub(super) fn activate(app: &mut App, action: &str) {
    let Some((chosen, sources)) = app.menu.send_to.take_activation(action) else {
        app.menu.send_to.clear();
        return;
    };
    match chosen {
        SendToAction::DriveRoot { device_id } => {
            crate::transfer::send_to_removable_device(app, device_id, sources);
        }
        SendToAction::Recent {
            device_id,
            relative,
        } => {
            crate::transfer::send_to_recent_destination(app, device_id, relative, sources);
        }
        SendToAction::ChooseFolder { device_id } => {
            crate::chooser::floating::send_to(app, device_id, sources);
        }
    }
}

fn device_submenu_id(device_id: &str) -> String {
    format!("{ACTION_PREFIX}device:{device_id}")
}

fn root_action_id(device_id: &str) -> String {
    format!("{ACTION_PREFIX}root:{device_id}")
}

fn recent_action_id(device_id: &str, index: usize) -> String {
    format!("{ACTION_PREFIX}recent:{device_id}:{index}")
}

fn choose_action_id(device_id: &str) -> String {
    format!("{ACTION_PREFIX}choose:{device_id}")
}

fn build_device_items(preferences: &Preferences) -> (Vec<Item>, HashMap<String, SendToAction>) {
    let destinations = removable::removable_destinations();
    let mut items = Vec::with_capacity(destinations.len());
    let mut actions = HashMap::new();
    for destination in &destinations {
        let remembered = preferences.send_to_recent_destinations(&destination.id);
        let recent = removable::send_to_recent_folders(destination, remembered);
        items.push(build_device_submenu(destination, &recent, &mut actions));
    }
    (items, actions)
}

fn build_device_submenu(
    destination: &RemovableDestination,
    recent: &[PathBuf],
    actions: &mut HashMap<String, SendToAction>,
) -> Item {
    let root_id = root_action_id(&destination.id);
    actions.insert(
        root_id.clone(),
        SendToAction::DriveRoot {
            device_id: destination.id.clone(),
        },
    );
    let mut root_items = Vec::with_capacity(1 + recent.len());
    root_items.push(Item::new(root_id, tr("Drive root")));
    for (index, relative) in recent.iter().enumerate() {
        let id = recent_action_id(&destination.id, index);
        actions.insert(
            id.clone(),
            SendToAction::Recent {
                device_id: destination.id.clone(),
                relative: relative.clone(),
            },
        );
        let label =
            rust_i18n::t!("%{folder} (recent)", folder = relative.to_string_lossy()).into_owned();
        root_items.push(Item::new(id, label));
    }
    let choose_id = choose_action_id(&destination.id);
    actions.insert(
        choose_id.clone(),
        SendToAction::ChooseFolder {
            device_id: destination.id.clone(),
        },
    );
    let choose_section = Section::new([Item::new(choose_id, tr("Choose folder…"))]);
    Item::submenu(
        device_submenu_id(&destination.id),
        destination.name.clone(),
        [Section::new(root_items), choose_section],
    )
    .icon(IconName::Drive)
}

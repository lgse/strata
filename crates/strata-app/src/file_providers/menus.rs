// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    rc::Rc,
};

use strata_components::context_menu::{ContextMenuState, Item, MenuIcon, MenuModel, Section};
use strata_fs::services::file_providers::{self as protocol, MenuAction, Placement};

use super::Provider;

pub(super) type MenuKey = (Vec<String>, bool);
pub(super) type MenuResult = Vec<(usize, MenuAction)>;
pub(super) type Leaves = HashMap<(usize, String), Option<String>>;

pub(crate) const ACTION_PREFIX: &str = "provider:";

/// Tracks the one open context menu's provider sections and leaf `context` tokens.
#[derive(Default)]
pub(super) struct OpenMenu {
    key: Option<MenuKey>,
    send_to_available: bool,
    sections: Vec<Section>,
    send_to: Vec<Item>,
    leaves: Leaves,
    /// Set while the menu is concealed for the providers' answers.
    waiting: Rc<Cell<bool>>,
}

impl OpenMenu {
    pub(super) fn clear(&mut self) {
        self.waiting.set(false);
        self.key = None;
        self.send_to_available = false;
        self.sections.clear();
        self.send_to.clear();
        self.leaves.clear();
    }

    pub(super) fn key(&self) -> Option<&MenuKey> {
        self.key.as_ref()
    }

    /// A flag that stays set until the wait ends or the menu goes away.
    pub(super) fn begin_wait(&mut self) -> Rc<Cell<bool>> {
        self.waiting = Rc::new(Cell::new(true));
        self.waiting.clone()
    }

    pub(super) fn send_to_available(&self) -> bool {
        self.send_to_available
    }

    /// Starts watching a newly opened menu and returns its initial cached provider sections.
    #[cfg(test)]
    pub(super) fn begin(
        &mut self,
        key: Option<MenuKey>,
        built: (Vec<Section>, Leaves),
    ) -> Vec<Section> {
        let (sections, leaves) = built;
        self.begin_with_send_to(key, false, (sections, Vec::new(), leaves))
            .0
    }

    pub(super) fn begin_with_send_to(
        &mut self,
        key: Option<MenuKey>,
        send_to_available: bool,
        built: (Vec<Section>, Vec<Item>, Leaves),
    ) -> (Vec<Section>, Vec<Item>) {
        self.clear();
        let Some(key) = key else {
            return (Vec::new(), Vec::new());
        };
        let (sections, send_to, leaves) = built;
        self.key = Some(key);
        self.send_to_available = send_to_available;
        self.sections = sections.clone();
        self.send_to = send_to.clone();
        self.leaves = leaves;
        (sections, send_to)
    }

    #[cfg(test)]
    pub(super) fn refresh(
        &mut self,
        state: &mut ContextMenuState,
        provider_slot: usize,
        built: (Vec<Section>, Leaves),
    ) -> bool {
        let (sections, leaves) = built;
        self.refresh_with_send_to(
            state,
            provider_slot,
            (sections, Vec::new(), leaves),
            |_, _| {},
        )
    }

    pub(super) fn refresh_with_send_to(
        &mut self,
        state: &mut ContextMenuState,
        provider_slot: usize,
        built: (Vec<Section>, Vec<Item>, Leaves),
        apply_send_to: impl FnOnce(&mut MenuModel, Vec<Item>),
    ) -> bool {
        let (sections, send_to, leaves) = built;
        // Always update leaf context tokens in place, even when labels and structure match.
        self.leaves = leaves;
        if self.sections == sections && self.send_to == send_to {
            return false;
        }
        let Some(mut model) = state.model().cloned() else {
            return false;
        };
        self.sections = sections.clone();
        self.send_to = send_to.clone();
        splice_provider_sections(&mut model, provider_slot, sections);
        apply_send_to(&mut model, send_to);
        state.update_model(model);
        true
    }

    /// Resolves a clicked `"provider:<idx>:<id>"` action against the latest menu state.
    pub(super) fn take_activation(&mut self, action: &str) -> Option<ChosenAction> {
        let (provider, action_id) = parse_action_id(action)?;
        let (paths, background) = self.key.clone()?;
        let context = self.leaves.get(&(provider, action_id.clone()))?.clone();
        self.clear();
        Some(ChosenAction {
            provider,
            paths,
            background,
            action_id,
            context,
        })
    }
}

pub(super) struct ChosenAction {
    pub(super) provider: usize,
    pub(super) paths: Vec<String>,
    pub(super) background: bool,
    pub(super) action_id: String,
    pub(super) context: Option<String>,
}

/// Converts native `paths` into a validated [`MenuKey`], or `None` when ineligible.
pub(super) fn menu_key(paths: &[PathBuf], background: bool) -> Option<MenuKey> {
    if paths.is_empty() || paths.len() > protocol::PATH_LIMIT {
        return None;
    }
    let strings = paths
        .iter()
        .map(|p| p.to_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    protocol::selection_fits(&strings).then_some((strings, background))
}

pub(crate) fn is_provider_action(action: &str) -> bool {
    action.starts_with(ACTION_PREFIX)
}

pub(crate) fn splice_provider_sections(
    model: &mut MenuModel,
    provider_slot: usize,
    sections: Vec<Section>,
) {
    model
        .sections
        .retain(|section| !is_provider_section(section));
    let slot = provider_slot.min(model.sections.len());
    model.sections.splice(slot..slot, sections);
}

fn is_provider_section(section: &Section) -> bool {
    section
        .items
        .iter()
        .any(|item| is_provider_action(&item.action))
}

fn parse_action_id(action: &str) -> Option<(usize, String)> {
    let rest = action.strip_prefix(ACTION_PREFIX)?;
    let (provider_str, id) = rest.split_once(':')?;
    let provider = provider_str.parse::<usize>().ok()?;
    (!id.is_empty()).then(|| (provider, id.to_owned()))
}

fn format_action_id(provider: usize, id: &str) -> String {
    format!("{ACTION_PREFIX}{provider}:{id}")
}

fn format_submenu_id(provider: usize) -> String {
    format!("{ACTION_PREFIX}{provider}:send-to")
}

/// The provider's declared manifest artwork, or its category fallback icon.
pub(super) fn provider_icon(provider: &Provider) -> MenuIcon {
    match &provider.heading_icon {
        Some(artwork) => MenuIcon::Pixels(artwork.clone()),
        None => MenuIcon::Named(super::category_icon(provider.category)),
    }
}

/// Placement only applies to root actions, and only where `Send to…` exists.
fn placed(action: &mut MenuAction, root: bool, send_to_available: bool) {
    if !root || !send_to_available {
        action.placement = None;
    }
    for child in action.children.iter_mut().flatten() {
        placed(child, false, send_to_available);
    }
}

fn single_entry(actions: &[MenuAction]) -> bool {
    matches!(
        actions,
        [action] if action.placement == Some(Placement::SendToEntry) && action.children.is_none()
    )
}

#[cfg(test)]
pub(super) fn build_sections_and_leaves(
    providers: &[Provider],
    result: MenuResult,
) -> (Vec<Section>, Leaves) {
    let (sections, _send_to, leaves) = build_menu(providers, result, false);
    (sections, leaves)
}

pub(super) fn build_menu(
    providers: &[Provider],
    result: MenuResult,
    send_to_available: bool,
) -> (Vec<Section>, Vec<Item>, Leaves) {
    let mut section_groups: BTreeMap<usize, Vec<MenuAction>> = BTreeMap::new();
    let mut send_to_groups: BTreeMap<usize, Vec<MenuAction>> = BTreeMap::new();
    for (provider, mut action) in result {
        placed(&mut action, true, send_to_available);
        let target = match action.placement {
            Some(Placement::SendTo | Placement::SendToEntry) => &mut send_to_groups,
            Some(Placement::Unrecognized) | None => &mut section_groups,
        };
        target.entry(provider).or_default().push(action);
    }
    let mut leaves = HashMap::new();
    let sections = build_inline_sections(providers, section_groups, &mut leaves);
    let send_to = build_send_to_items(providers, send_to_groups, &mut leaves);
    (sections, send_to, leaves)
}

fn build_inline_sections(
    providers: &[Provider],
    groups: BTreeMap<usize, Vec<MenuAction>>,
    leaves: &mut Leaves,
) -> Vec<Section> {
    let mut sections = Vec::with_capacity(groups.len());
    for (provider, actions) in groups {
        let Some(info) = providers.get(provider) else {
            continue;
        };
        let built: Vec<Item> = actions
            .iter()
            .map(|action| build_item(provider, info, action, leaves))
            .collect();
        if !built.is_empty() {
            let mut section = Section::new(built).labelled(info.name.clone());
            if let Some(icon) = &info.heading_icon {
                section = section.icon(icon.clone());
            }
            sections.push(section);
        }
    }
    sections
}

fn build_send_to_items(
    providers: &[Provider],
    groups: BTreeMap<usize, Vec<MenuAction>>,
    leaves: &mut Leaves,
) -> Vec<Item> {
    let mut items = Vec::with_capacity(groups.len());
    for (provider, actions) in groups {
        let Some(info) = providers.get(provider) else {
            continue;
        };
        if single_entry(&actions) {
            let mut item = build_item(provider, info, &actions[0], leaves);
            if item.icon.is_none() {
                item = item.icon(provider_icon(info));
            }
            items.push(item);
        } else {
            let built: Vec<Item> = actions
                .iter()
                .map(|action| build_item(provider, info, action, leaves))
                .collect();
            if !built.is_empty() {
                let submenu = Item::submenu(
                    format_submenu_id(provider),
                    info.name.clone(),
                    [Section::new(built)],
                )
                .icon(provider_icon(info));
                items.push(submenu);
            }
        }
    }
    items
}

fn build_item(provider: usize, info: &Provider, action: &MenuAction, leaves: &mut Leaves) -> Item {
    let id = format_action_id(provider, &action.id);
    let mut item = if let Some(children) = &action.children {
        let sub_items: Vec<Item> = children
            .iter()
            .map(|child| build_item(provider, info, child, leaves))
            .collect();
        Item::submenu(id, action.label.clone(), [Section::new(sub_items)])
    } else {
        leaves.insert((provider, action.id.clone()), action.context.clone());
        Item::new(id, action.label.clone())
    };
    if let Some(icon) = action.icon.as_deref().and_then(|key| info.icons.get(key)) {
        item = item.icon(icon.clone());
    }
    item
}

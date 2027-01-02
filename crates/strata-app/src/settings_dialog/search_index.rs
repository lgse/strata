// SPDX-License-Identifier: MIT

use std::rc::Rc;
use std::sync::Arc;

use strata_components::controls::settings_search::{IndexPage, IndexRow, SearchIndex};
use strata_desktop::{
    build_info::updater_enabled,
    keys::{
        Keymap,
        Keys::One,
        bindings::{REFERENCE, SIDEBAR_FOCUS, TENXER_MODE},
        label_in,
    },
};
use strata_fs::services::ActionCatalog;
use strata_plugin_ir::{PluginDescriptor, PluginKind, SettingFieldKind, SettingFieldSchema};

use crate::plugins::PluginText;

#[cfg(test)]
mod tests;

pub(super) const CUSTOM_ACTIONS: &str = "custom-actions";
pub(super) const KEYBOARD_SHORTCUTS: &str = "keyboard-shortcuts";
const PLUGINS_ENABLE_DESCRIPTION: &str = "Run custom Luau plugins for file previews, folder annotations, sidebar sections, and search sources.";

struct TargetDef {
    id: &'static str,
    page: &'static str,
    section: Option<&'static str>,
    title: &'static str,
    aliases: &'static str,
}

macro_rules! row {
    ($id:expr, $page:expr, $section:expr, $title:expr, $aliases:expr $(,)?) => {
        TargetDef {
            id: $id,
            page: $page,
            section: if $section.is_empty() {
                None
            } else {
                Some($section)
            },
            title: $title,
            aliases: $aliases,
        }
    };
}

const TARGETS: &[TargetDef] = &[
    row!(
        "language",
        "general",
        "language-units",
        "Language",
        "locale translation auto detect restart English Polski Polish Français Deutsch Español 日本語 Português 한국어 Tiếng Việt Italiano Magyar Hungarian Türkçe Turkish Русский Svenska Swedish Čeština Czech Nederlands Dutch Українська Ukrainian 简体中文 正體中文",
    ),
    row!(
        "units",
        "general",
        "language-units",
        "Units",
        "metric imperial kilometres miles metres feet distance elevation route gpx fit kml",
    ),
    row!(
        "peeking",
        "general",
        "browsing",
        "Folder peeking",
        "browsing preview folders pane"
    ),
    row!(
        "preview-destination",
        "general",
        "browsing",
        "Open previews in",
        "browsing preview panel separate floating quickview",
    ),
    row!(
        "previews",
        "general",
        "browsing",
        "Single-click file previews",
        "browsing quick preview selecting supported files",
    ),
    row!(
        "preview-autoplay",
        "general",
        "browsing",
        "Autoplay media previews",
        "browsing video audio gif playback paused sound",
    ),
    row!(
        "preview-video-start",
        "general",
        "browsing",
        "Video preview start",
        "browsing video playback position seek skip intro offset percent",
    ),
    row!(
        "render-documents",
        "general",
        "browsing",
        "Render documents by default",
        "browsing preview markdown md html rendered source view",
    ),
    row!(
        "arrow-scope",
        "general",
        "browsing",
        "Keep arrows in file list",
        "browsing keyboard navigation focus sidebar toolbar",
    ),
    row!(
        "touchpad-scroll-speed",
        "general",
        "browsing",
        "Touchpad scroll speed",
        "browsing touchpad trackpad scroll scrolling speed sensitivity two finger gesture fast slow",
    ),
    row!(
        "columns-sizes",
        "general",
        "browsing",
        "Show sizes in Columns view",
        "columns miller size sizes folders count counts items metadata filenames",
    ),
    row!(
        "columns-mirror",
        "general",
        "browsing",
        "Mirror columns selection",
        "browsing columns keyboard selection next pane folders",
    ),
    row!(
        "columns-width",
        "general",
        "browsing",
        "Default column width",
        "browsing columns miller default base width pixels size wider narrow",
    ),
    row!(
        "columns-width-ratio",
        "general",
        "browsing",
        "Column width ratio",
        "browsing columns miller width ratio proportions wider scale panes",
    ),
    row!(
        "tenxer",
        "general",
        "browsing",
        "10xer mode",
        "browsing keyboard modal prompts footer commands experimental",
    ),
    row!(
        "hints",
        "general",
        "browsing",
        "Show %{reference_keys} Shortcuts button",
        "browsing keyboard keybindings hints shortcuts reference help footer",
    ),
    row!(
        "folder-views",
        "general",
        "browsing",
        "Remember sort and icon size per folder",
        "browsing per folder sort order thumbnail size view state",
    ),
    row!(
        "folder-view-modes",
        "general",
        "browsing",
        "Remember view per folder",
        "browsing per folder view mode columns icons list remember",
    ),
    row!(
        "default-view",
        "general",
        "browsing",
        "Default view",
        "browsing view mode columns icons list per folder",
    ),
    row!(
        "default-sort",
        "general",
        "browsing",
        "Default sort",
        "browsing sort order name size modified type ascending descending",
    ),
    row!(
        "hidden-last",
        "general",
        "browsing",
        "Hidden files last",
        "browsing sort order hidden files dotfiles bottom end after visible",
    ),
    row!(
        "forget-folder-views",
        "general",
        "browsing",
        "Forget all folder settings",
        "browsing reset clear per folder sort thumbnail size",
    ),
    row!(
        "type-search",
        "general",
        "search",
        "Type to search",
        "filter keyboard typing pane"
    ),
    row!(
        "subfolders",
        "general",
        "search",
        "Include subfolders",
        "filter search recursive nested directories",
    ),
    row!(
        "search-results",
        "general",
        "search",
        "Open search results directly",
        "launch files quick preview",
    ),
    row!(
        "search-time-limit",
        "general",
        "search",
        "Search time limit",
        "search filter indexing walk timeout seconds minutes slow network mount partial results",
    ),
    row!(
        "search-entry-limit",
        "general",
        "search",
        "Search entry limit",
        "search filter indexing walk maximum files folders entries memory partial results",
    ),
    row!(
        "search-exclusions",
        "general",
        "search",
        "Global search exclusions",
        "search filter exclusions exclude folders directories ignore venv prune",
    ),
    row!(
        "sidebar-places",
        "general",
        "sidebar",
        "Items shown in sidebar",
        "sidebar places hide show home trash network recent shares desktop documents downloads music pictures videos folder",
    ),
    row!(
        "sidebar-system-mounts",
        "general",
        "sidebar",
        "Show system drives",
        "sidebar devices root system internal drives mounts disks partitions storage space",
    ),
    row!(
        "opening",
        "general",
        "opening",
        "Opening items",
        "single double click activation columns icons list files folders",
    ),
    row!(
        "terminal",
        "general",
        "terminal",
        "Terminal",
        "terminal emulator console shell command prompt custom auto detect xdg-terminal-exec",
    ),
    row!(
        "templates",
        "general",
        "templates",
        "Document templates",
        "templates new document file create copy right click context menu",
    ),
    row!(
        "document-templates",
        "general",
        "templates",
        "Enable document templates",
        "templates new document enable disable turn on off show hide right click context menu",
    ),
    row!(
        "transfers",
        "general",
        "transfers",
        "Drag & drop to another device",
        "file transfers copy move ask drive share cross volume",
    ),
    row!(
        "drag-hover-navigation",
        "general",
        "transfers",
        "Open folders and switch tabs while dragging",
        "file transfers drag drop hover navigation spring loading",
    ),
    row!(
        "open-after-drop",
        "general",
        "transfers",
        "Open folder after dropping files",
        "file transfers drag drop destination navigate reveal copy move",
    ),
    row!(
        "date-format",
        "general",
        "date-time",
        "Modified date format",
        "date time format relative iso 8601 long absolute modified timestamp clock appearance created custom system locale strftime",
    ),
    row!(
        "watch-network-folders",
        "general",
        "performance",
        "Watch network folders",
        "performance network share nfs smb sftp remote changes check refresh reload monitor",
    ),
    row!(
        "thumbnail-workers",
        "general",
        "performance",
        "Thumbnail workers",
        "performance parallel concurrency cpu memory sandbox decoder pool",
    ),
    row!(
        "video",
        "general",
        "performance",
        "Hardware-accelerated video previews",
        "performance gpu thumbnails decoding backend automatic va api vulkan software",
    ),
    row!(
        "window-minimize",
        "general",
        "window-buttons",
        "Show minimize button",
        "window buttons header top bar titlebar controls hide",
    ),
    row!(
        "window-maximize",
        "general",
        "window-buttons",
        "Show maximize button",
        "window buttons header top bar titlebar controls restore hide",
    ),
    row!(
        "window-close",
        "general",
        "window-buttons",
        "Show close button",
        "window buttons header top bar titlebar controls hide",
    ),
    row!(
        "desktop",
        "general",
        "desktop-integration",
        "System file manager",
        "desktop integration configure portal file chooser open save dialog default file manager",
    ),
    row!(
        "shared-chooser-folder",
        "general",
        "desktop-integration",
        "Share the last folder across apps",
        "desktop integration portal file chooser open save dialog download export remember directory",
    ),
    row!(
        "udiskie-unlock",
        "general",
        "desktop-integration",
        "Unlock encrypted volumes",
        "encrypted luks password udiskie automount usb volume desktop integration omarchy",
    ),
    row!(
        "default-directory",
        "general",
        "startup",
        "Default directory",
        "startup launch home folder reset",
    ),
    row!(
        "restore-tabs",
        "general",
        "startup",
        "Restore open tabs",
        "startup launch session reopen tabs",
    ),
    row!(
        "encrypted-volume-data",
        "general",
        "privacy",
        "Keep encrypted volumes' data on the volume",
        "privacy encrypted volume luks thumbnails folder history cache lock",
    ),
    row!(
        "encrypted-volume-thumbnails",
        "general",
        "privacy",
        "Thumbnails on the system disk",
        "privacy encrypted volume luks thumbnails cache remove clean system disk",
    ),
    row!(
        "system-light-dark-mode",
        "theme",
        "theme-source",
        "Follow system light/dark mode",
        "light dark mode day night appearance color scheme",
    ),
    row!(
        "omarchy",
        "theme",
        "theme-source",
        "Follow Omarchy",
        "appearance system theme quattro",
    ),
    row!(
        "omarchy-variant",
        "theme",
        "theme-source",
        "Omarchy variant",
        "appearance system theme quattro palette original normal darker dark high contrast brightness",
    ),
    row!(
        "current-theme",
        "theme",
        "theme-source",
        "Current theme",
        "appearance palette colors selected theme",
    ),
    row!(
        "themes",
        "theme",
        "theme-library",
        "Theme library",
        "appearance colors custom themes add edit light dark",
    ),
    row!(
        "interface-font",
        "theme",
        "text-group",
        "Interface font",
        "appearance font typeface family typography",
    ),
    row!(
        "font-weight",
        "theme",
        "text-group",
        "Font weight",
        "appearance font weight bold light thin thick heavy typography",
    ),
    row!(
        "text",
        "theme",
        "text-group",
        "Text size",
        "appearance font typography pixels zoom scaling"
    ),
    row!(
        "roundness",
        "theme",
        "shape",
        "Corner roundness",
        "appearance corners radius rounded square shape borders omarchy hyprland override reset",
    ),
    row!(
        "scrollbar-expand-on-hover",
        "theme",
        "scrollbars",
        "Expand scrollbars on hover",
        "appearance scrollbars scroll bar widen expand hover thick grab accessibility",
    ),
    row!(
        "scrollbar-hover-width",
        "theme",
        "scrollbars",
        "Expanded scrollbar width",
        "appearance scrollbars scroll bar width thickness size pixels hover",
    ),
    row!(
        "file-icon-colors",
        "theme",
        "file-icons",
        "File icon colors",
        "appearance file type icons brand palette accent theme monochrome category colors catppuccin",
    ),
    row!(
        "show-thumbnails",
        "theme",
        "file-icons",
        "Show thumbnails",
        "appearance images pictures photos videos documents thumbnails icons previews disable",
    ),
    row!(
        "stl-thumbnails",
        "theme",
        "file-icons",
        "STL model thumbnails",
        "appearance 3d stl models printing mesh rendered thumbnails icons",
    ),
    row!(
        "glow",
        "theme",
        "effects",
        "Element glow",
        "appearance effects dialogs menus shadows accent",
    ),
    row!(
        "transparency",
        "theme",
        "transparency",
        "Transparency effects",
        "appearance transparency opacity translucent alpha glass blur window see through",
    ),
    row!(
        "background-transparency",
        "theme",
        "transparency",
        "Background transparency",
        "appearance transparency opacity background pane preview translucent alpha",
    ),
    row!(
        "raised-transparency",
        "theme",
        "transparency",
        "Raised surface transparency",
        "appearance transparency opacity raised sidebar header tabs footer chrome translucent",
    ),
    row!(
        "frosted-glass",
        "theme",
        "transparency",
        "Frosted glass",
        "appearance frosted glass blur backdrop sheen translucent menus dialogs popovers compositor",
    ),
    row!(
        "unfocused-transparency",
        "theme",
        "transparency",
        "Unfocused window multiplier",
        "appearance transparency unfocused inactive focus window multiplier opacity",
    ),
    row!(
        "motion",
        "theme",
        "motion-group",
        "Reduce motion",
        "appearance disable animations"
    ),
    row!(
        CUSTOM_ACTIONS,
        "actions",
        "actions-group",
        "Custom actions",
        "scripts context menu commands automation python bash plugin extension",
    ),
    row!(
        "new-action",
        "actions",
        "actions-group",
        "New custom action",
        "create script context menu command",
    ),
    row!(
        "import-action",
        "actions",
        "actions-group",
        "Import custom action",
        "share copy actions folder",
    ),
    row!(
        "plugins-enabled",
        "plugins",
        "plugins-general",
        "Enable plugins",
        "plugins extensions luau previews annotations enable disable",
    ),
    row!(
        "plugins-folder",
        "plugins",
        "plugins-general",
        "Plugins folder",
        "plugins folder directory reload luau manifest",
    ),
    row!(
        "plugins-auto-updates",
        "plugins",
        "plugins-general",
        "Install plugin updates automatically",
        "automatic auto update upgrade community background",
    ),
    row!(
        KEYBOARD_SHORTCUTS,
        "keyboard",
        "keyboard-group",
        "Keyboard shortcuts",
        "keymap keybindings hotkeys accelerators rebind remap keys 10xer default reset",
    ),
    row!(
        "integrations",
        "integrations",
        "integrations-group",
        "Integrations",
        "add-ons addons plugins extensions providers catalog community browse download install extras third-party store kde connect localsend nextcloud dropbox cloud devices phone",
    ),
    row!(
        "check",
        "updates",
        "updates-status",
        "Check for updates",
        "version status install download upgrade"
    ),
    row!(
        "auto-updates",
        "updates",
        "updates-preferences",
        "Check for updates automatically",
        "startup github release",
    ),
    row!(
        "channel",
        "updates",
        "updates-preferences",
        "Release channel",
        "stable preview nightly builds"
    ),
    row!(
        "release",
        "updates",
        "updates-preferences",
        "Install a specific release",
        "rollback roll back downgrade older previous version choose pick",
    ),
    row!(
        "notes",
        "updates",
        "updates-notes",
        "Release notes",
        "what new changes changelog",
    ),
    row!(
        "diagnostics",
        "diagnostics",
        "diagnostics-group",
        "Run diagnostics",
        "troubleshoot troubleshooting problems health check dependencies missing packages report bug sandbox bubblewrap ffmpeg gvfs sftp smb udisks portal",
    ),
    row!(
        "version",
        "about",
        "about-build",
        "Version information",
        "strata build commit toolkit rune copy author",
    ),
    row!(
        "website",
        "about",
        "about-links",
        "Website",
        "links stratafiles home"
    ),
    row!(
        "source",
        "about",
        "about-links",
        "Source code",
        "links github repository"
    ),
    row!(
        "issue",
        "about",
        "about-links",
        "Report an issue",
        "links bug feedback"
    ),
    row!(
        "license",
        "about",
        "about-links",
        "License",
        "links mit copyright"
    ),
];

pub(super) fn section_heading(section: &str) -> Option<&'static str> {
    match section {
        "language-units" => Some("LANGUAGE & UNITS"),
        "browsing" => Some("BROWSING"),
        "search" => Some("SEARCH & FILTERING"),
        "sidebar" => Some("SIDEBAR"),
        "opening" => Some("OPENING ITEMS"),
        "terminal" => Some("TERMINAL"),
        "templates" => Some("TEMPLATES"),
        "transfers" => Some("FILE TRANSFERS"),
        "date-time" => Some("DATE & TIME"),
        "performance" => Some("PERFORMANCE"),
        "window-buttons" => Some("WINDOW BUTTONS"),
        "desktop-integration" => Some("DESKTOP INTEGRATION"),
        "startup" => Some("STARTUP"),
        "privacy" => Some("PRIVACY"),
        "theme-source" => Some("THEME"),
        "text-group" => Some("TEXT"),
        "shape" => Some("SHAPE"),
        "scrollbars" => Some("SCROLLBARS"),
        "file-icons" => Some("FILE ICONS"),
        "effects" => Some("EFFECTS"),
        "transparency" => Some("TRANSPARENCY"),
        "motion-group" => Some("MOTION"),
        "actions-group" => Some("CUSTOM ACTIONS"),
        "plugins-general" => Some("PLUGINS"),
        "plugins-installed" => Some("INSTALLED"),
        "plugins-settings" => Some("SETTINGS"),
        "updates-status" => Some("STATUS"),
        "updates-preferences" => Some("PREFERENCES"),
        "updates-notes" => Some("RELEASE NOTES"),
        "about-build" => Some("BUILD"),
        "about-links" => Some("LINKS"),
        _ => None,
    }
}

pub(super) fn translated(message: &str) -> String {
    let locale = rust_i18n::locale();
    translated_in(&locale, message)
}

fn translated_in(locale: &str, message: &str) -> String {
    rust_i18n::t!(
        message,
        locale = locale,
        reference_keys = label_in(locale, &One(REFERENCE.alternate(0).shown())),
        sidebar_focus_keys = label_in(locale, &One(SIDEBAR_FOCUS.shown())),
        tenxer_mode_keys = label_in(locale, &One(TENXER_MODE.shown()))
    )
    .into_owned()
}

fn translate_plain(locale: &str, message: &str) -> String {
    rust_i18n::t!(message, locale = locale).into_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Availability {
    pub(super) system: bool,
    pub(super) omarchy: bool,
    pub(super) udiskie: bool,
    pub(super) update_channel: bool,
    pub(super) update_release: bool,
    pub(super) update_notes: bool,
}

pub(super) struct IndexInputs<'a> {
    pub(super) avail: Availability,
    pub(super) keymap: &'a Rc<Keymap>,
    pub(super) catalog: Option<&'a Rc<ActionCatalog>>,
    pub(super) plugins: Option<&'a Arc<Vec<PluginDescriptor>>>,
    pub(super) plugins_revision: u64,
}

pub(super) struct IndexStamp {
    locale: String,
    updater: bool,
    avail: Availability,
    keymap: Option<Rc<Keymap>>,
    catalog: Option<Rc<ActionCatalog>>,
    plugins_revision: u64,
}

impl IndexStamp {
    pub(super) fn new(
        locale: String,
        avail: Availability,
        keymap: Option<Rc<Keymap>>,
        catalog: Option<Rc<ActionCatalog>>,
        plugins_revision: u64,
    ) -> Self {
        Self {
            locale,
            updater: updater_enabled(),
            avail,
            keymap,
            catalog,
            plugins_revision,
        }
    }

    pub(super) fn locale(&self) -> &str {
        &self.locale
    }

    pub(super) fn matches(&self, locale: &str, inputs: &IndexInputs<'_>) -> bool {
        self.locale == locale
            && self.updater == updater_enabled()
            && self.avail == inputs.avail
            && self.plugins_revision == inputs.plugins_revision
            && self
                .keymap
                .as_ref()
                .is_some_and(|cached| Rc::ptr_eq(cached, inputs.keymap))
            && match (&self.catalog, inputs.catalog) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

pub(super) fn build_index(
    revision: u64,
    avail: Availability,
    keymap: &Keymap,
    catalog: Option<&ActionCatalog>,
    plugins: Option<&[PluginDescriptor]>,
) -> SearchIndex {
    let locale = rust_i18n::locale();
    build_index_in(&locale, revision, avail, keymap, catalog, plugins)
}

fn build_index_in(
    locale: &str,
    revision: u64,
    avail: Availability,
    keymap: &Keymap,
    catalog: Option<&ActionCatalog>,
    plugins: Option<&[PluginDescriptor]>,
) -> SearchIndex {
    let settings_words = format!("settings {}", translate_plain(locale, "Settings"));
    let mut pages = vec![
        IndexPage::new("general", translate_plain(locale, "General")).keywords(&settings_words),
        IndexPage::new("theme", translate_plain(locale, "Appearance")).keywords(&settings_words),
        IndexPage::new("actions", translate_plain(locale, "Actions")).keywords(&settings_words),
    ];
    if cfg!(feature = "plugins") {
        pages.push(
            IndexPage::new("plugins", translate_plain(locale, "Plugins")).keywords(&settings_words),
        );
    }
    pages.extend([
        IndexPage::new("keyboard", translate_plain(locale, "Keyboard")).keywords(&settings_words),
        IndexPage::new("integrations", translate_plain(locale, "Integrations"))
            .keywords(&settings_words),
    ]);
    if updater_enabled() {
        pages.push(
            IndexPage::new("updates", translate_plain(locale, "Updates")).keywords(&settings_words),
        );
    }
    pages.push(
        IndexPage::new("diagnostics", translate_plain(locale, "Diagnostics"))
            .keywords(&settings_words),
    );
    pages.push(IndexPage::new("about", translate_plain(locale, "About")).keywords(&settings_words));

    let mut rows = Vec::new();
    for target in TARGETS {
        if !target_available(target, &avail) {
            continue;
        }
        let shown = translated_in(locale, target.title);
        let english = translated_in("en", target.title);
        let mut entry =
            IndexRow::new(target.id, target.page, shown.clone()).keywords(target.aliases);
        let keyword_key = format!("settings_keywords.{}", target.id);
        let localized_keywords = translate_plain(locale, &keyword_key);
        if localized_keywords != keyword_key && localized_keywords != target.aliases {
            entry = entry.keywords(localized_keywords);
        }
        if shown != english {
            entry = entry.source_title(english);
        }
        if let Some(sec) = target.section {
            entry = entry.section(sec);
            if let Some(heading) = section_heading(sec) {
                entry = entry.keywords(heading);
                let localized_heading = translate_plain(locale, heading);
                if localized_heading != heading {
                    entry = entry.keywords(localized_heading);
                }
            }
        }
        if target.id == "plugins-enabled" {
            push_localized_keyword(
                &mut entry.keywords,
                locale,
                &PluginText::strata(),
                PLUGINS_ENABLE_DESCRIPTION,
            );
        }
        rows.push(entry);
    }
    if let Some(catalog) = catalog {
        append_custom_actions(&mut rows, locale, catalog);
    }
    if cfg!(feature = "plugins")
        && let Some(plugins) = plugins
    {
        append_plugins(&mut rows, locale, plugins);
    }
    for target in super::keyboard::search_targets(keymap, catalog) {
        rows.push(
            IndexRow::member(target.id, "keyboard", KEYBOARD_SHORTCUTS, target.names)
                .keywords(target.aliases),
        );
    }
    SearchIndex {
        revision,
        pages,
        rows,
    }
}

fn append_custom_actions(rows: &mut Vec<IndexRow>, locale: &str, catalog: &ActionCatalog) {
    for action in catalog.actions() {
        let mut entry = IndexRow::member(
            super::actions::action_target_id(action.id()),
            "actions",
            CUSTOM_ACTIONS,
            action.id(),
        )
        .section("actions-group");
        entry.title = Some(action.name().to_owned());
        if let Some(description) = action
            .definition
            .description
            .as_deref()
            .filter(|text| !text.is_empty())
        {
            entry = entry.keywords(description);
        }
        rows.push(entry);
    }
    let localized_problems = translate_plain(locale, "PROBLEMS");
    for failure in catalog.failures() {
        let mut entry = IndexRow::member(
            super::actions::problem_target_id(&failure.directory),
            "actions",
            CUSTOM_ACTIONS,
            "problems",
        )
        .section("actions-group");
        entry.title = Some(failure.directory.clone());
        if !localized_problems.eq_ignore_ascii_case("problems") {
            entry = entry.keywords(&localized_problems);
        }
        let user_error = failure.error.user_message();
        let english_error = failure.error.to_string();
        entry = entry.keywords(&user_error);
        if english_error != user_error {
            entry = entry.keywords(english_error);
        }
        rows.push(entry);
    }
}

fn push_localized_keyword(buf: &mut String, locale: &str, text: &PluginText, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return;
    }
    let localized = text.tr_in(locale, trimmed);
    push_keyword(buf, &localized);
    if localized != trimmed {
        push_keyword(buf, trimmed);
    }
}

fn append_plugins(rows: &mut Vec<IndexRow>, locale: &str, plugins: &[PluginDescriptor]) {
    for desc in plugins {
        let text = PluginText::of(desc);
        let shown_name = text.tr_in(locale, &desc.manifest.name);
        rows.push(build_plugin_row(locale, desc, &shown_name));
        append_plugin_setting_rows(rows, locale, desc, &shown_name);
    }
}

fn build_plugin_row(locale: &str, desc: &PluginDescriptor, shown_name: &str) -> IndexRow {
    let text = &PluginText::of(desc);
    let mut plugin_row = IndexRow::new(
        super::plugins::plugin_target_id(&desc.manifest.id),
        "plugins",
        shown_name.to_owned(),
    )
    .section("plugins-installed")
    .keywords(&desc.manifest.id);
    if shown_name != desc.manifest.name {
        plugin_row = plugin_row.source_title(&desc.manifest.name);
    }
    push_localized_keyword(
        &mut plugin_row.keywords,
        locale,
        text,
        &desc.manifest.description,
    );
    append_plugin_kind_keywords(&mut plugin_row, locale, desc);
    append_plugin_preview_keywords(&mut plugin_row, desc);
    append_plugin_annotation_keywords(&mut plugin_row, locale, desc);
    append_plugin_sidebar_keywords(&mut plugin_row, locale, desc);
    append_plugin_search_keywords(&mut plugin_row, locale, desc);
    append_plugin_capability_keywords(&mut plugin_row, locale, desc);
    plugin_row
}

fn append_plugin_kind_keywords(row: &mut IndexRow, locale: &str, desc: &PluginDescriptor) {
    if desc.manifest.has_kind(PluginKind::Preview) {
        push_localized_keyword(&mut row.keywords, locale, &PluginText::strata(), "Preview");
    }
    if desc.manifest.has_kind(PluginKind::Annotations) {
        push_localized_keyword(
            &mut row.keywords,
            locale,
            &PluginText::strata(),
            "Annotations",
        );
    }
    if desc.manifest.has_kind(PluginKind::Sidebar) {
        push_localized_keyword(&mut row.keywords, locale, &PluginText::strata(), "Sidebar");
    }
    if desc.manifest.has_kind(PluginKind::Search) {
        push_localized_keyword(&mut row.keywords, locale, &PluginText::strata(), "Search");
    }
}

fn append_plugin_preview_keywords(row: &mut IndexRow, desc: &PluginDescriptor) {
    let Some(matcher) = &desc.manifest.preview else {
        return;
    };
    for ext in &matcher.extensions {
        let clean = ext.trim().trim_start_matches('.');
        if !clean.is_empty() {
            push_keyword(&mut row.keywords, clean);
            push_keyword(&mut row.keywords, &format!(".{clean}"));
        }
    }
    for mime in &matcher.mime_types {
        push_keyword(&mut row.keywords, mime.trim());
    }
    for glob in &matcher.filename_globs {
        push_keyword(&mut row.keywords, glob);
    }
}

fn append_plugin_annotation_keywords(row: &mut IndexRow, locale: &str, desc: &PluginDescriptor) {
    let Some(annotations) = &desc.manifest.annotations else {
        return;
    };
    let text = &PluginText::of(desc);
    for col in &annotations.columns {
        push_localized_keyword(&mut row.keywords, locale, text, &col.title);
        push_keyword(&mut row.keywords, &col.id);
    }
}

fn append_plugin_sidebar_keywords(row: &mut IndexRow, locale: &str, desc: &PluginDescriptor) {
    let Some(sidebar) = &desc.manifest.sidebar else {
        return;
    };
    let text = &PluginText::of(desc);
    for sec in &sidebar.sections {
        push_localized_keyword(&mut row.keywords, locale, text, &sec.title);
        push_keyword(&mut row.keywords, &sec.id);
    }
}

fn append_plugin_search_keywords(row: &mut IndexRow, locale: &str, desc: &PluginDescriptor) {
    let Some(search) = &desc.manifest.search else {
        return;
    };
    let text = &PluginText::of(desc);
    push_localized_keyword(&mut row.keywords, locale, text, &search.label);
}

fn append_plugin_capability_keywords(row: &mut IndexRow, locale: &str, desc: &PluginDescriptor) {
    for cap in &desc.manifest.capabilities {
        push_keyword(&mut row.keywords, cap.as_str());
        if *cap == strata_plugin_ir::Capability::UnixHttp {
            push_localized_keyword(
                &mut row.keywords,
                locale,
                &PluginText::strata(),
                "plugin_capability.unix_http",
            );
            push_keyword(&mut row.keywords, "socket");
        }
    }
    if let Some(process) = &desc.manifest.process {
        for prog in &process.allowed_programs {
            push_keyword(&mut row.keywords, prog.trim());
        }
    }
    if let Some(unix_http) = &desc.manifest.unix_http {
        for sock in &unix_http.allowed_sockets {
            let trimmed = sock.trim();
            push_keyword(&mut row.keywords, trimmed);
            if let Some(leaf) = std::path::Path::new(trimmed)
                .file_name()
                .and_then(|n| n.to_str())
            {
                push_keyword(&mut row.keywords, leaf);
            }
        }
        for path in &unix_http.allowed_paths {
            push_keyword(&mut row.keywords, path.trim());
        }
    }
}

fn append_plugin_setting_rows(
    rows: &mut Vec<IndexRow>,
    locale: &str,
    desc: &PluginDescriptor,
    shown_name: &str,
) {
    let text = &PluginText::of(desc);
    for field in &desc.manifest.settings_schema {
        let shown_label = text.tr_in(locale, &field.label);
        let mut field_row = IndexRow::new(
            super::plugins::setting_target_id(&desc.manifest.id, &field.key),
            "plugins",
            shown_label.clone(),
        )
        .section("plugins-settings")
        .keywords(shown_name)
        .keywords(&desc.manifest.id)
        .keywords(&field.key);
        if shown_label != field.label {
            field_row = field_row.source_title(&field.label);
        }
        if shown_name != desc.manifest.name {
            push_keyword(&mut field_row.keywords, &desc.manifest.name);
        }
        if let Some(desc_text) = field.description.as_deref() {
            push_localized_keyword(&mut field_row.keywords, locale, text, desc_text);
        }
        if let Some(sec) = field.section.as_deref() {
            push_localized_keyword(&mut field_row.keywords, locale, text, sec);
        }
        append_schema_field_keywords(&mut field_row, locale, text, field);
        rows.push(field_row);
    }
}

fn push_keyword(buf: &mut String, word: &str) {
    if word.is_empty() {
        return;
    }
    if !buf.is_empty() {
        buf.push(' ');
    }
    buf.push_str(word);
}

fn append_schema_field_keywords(
    row: &mut IndexRow,
    locale: &str,
    text: &PluginText,
    field: &SettingFieldSchema,
) {
    match &field.kind {
        SettingFieldKind::Enum { options } => {
            for opt in options {
                push_localized_keyword(&mut row.keywords, locale, text, &opt.label);
                push_keyword(&mut row.keywords, &opt.value);
                if let Some(desc) = opt.description.as_deref() {
                    push_localized_keyword(&mut row.keywords, locale, text, desc);
                }
            }
        }
        SettingFieldKind::ObjectList { item_fields } => {
            for sub in item_fields {
                push_localized_keyword(&mut row.keywords, locale, text, &sub.label);
                push_keyword(&mut row.keywords, &sub.key);
                if let Some(desc) = sub.description.as_deref() {
                    push_localized_keyword(&mut row.keywords, locale, text, desc);
                }
                append_schema_field_keywords(row, locale, text, sub);
            }
        }
        _ => {}
    }
}

fn target_available(target: &TargetDef, avail: &Availability) -> bool {
    match target.id {
        "system-light-dark-mode" => avail.system,
        "omarchy" | "omarchy-variant" => avail.omarchy,
        "udiskie-unlock" => avail.udiskie,
        "channel" => updater_enabled() && avail.update_channel,
        "release" => updater_enabled() && avail.update_release,
        "notes" => updater_enabled() && avail.update_notes,
        _ if target.page == "updates" => updater_enabled(),
        _ if target.page == "plugins" => cfg!(feature = "plugins"),
        _ => true,
    }
}

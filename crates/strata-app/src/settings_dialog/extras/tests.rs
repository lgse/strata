// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fs, path::PathBuf, rc::Rc, sync::Arc};

use rune::{Key, Mods};
use serde_json::{Value, json};
use strata_components::sidebar::Step;
use strata_core::i18n::{count, join_sentences, list, tr};
use strata_desktop::services::{
    extras::{ExtrasSource, IndexCache, moved},
    integration_catalog::{Status, parse},
};
use strata_fs::services::error_detail;
use strata_test_support::FileServer;

use super::{
    BROWSE_KEY, Page, UPDATE_ALL_KEY,
    actions::{cancel_key, confirm_key, install_key, remove_key, restore_key, update_key},
    plugin_list::dismiss_key,
    updates,
};
use crate::{
    commands::{self, On},
    host::offscreen::Offscreen,
    launch::Initial,
    plugins::{PluginService, TestServiceGuard, install_test_service},
    settings_dialog::{
        PageId, close_settings,
        tests::{click, element_help, has_state, press as press_key, type_text},
    },
    shell,
    sidebar::update_notice::EXTRAS_KEY,
    test_support::{
        PATIENCE, hosted,
        view::{self, idle},
    },
};

const MODULE: &str = "settings_dialog::extras::tests";
const COMMITS: [&str; 2] = [
    "1111111111111111111111111111111111111111",
    "2222222222222222222222222222222222222222",
];
const PLUGIN: &str = "ada.words";
const INTEGRATION: &str = "demo";

type Files = BTreeMap<&'static str, String>;

/// The extras repository, on this computer.
struct Repository {
    server: FileServer,
    releases: usize,
}

impl Repository {
    /// Publishes `entries`, each an index entry without its file hashes and the files.
    fn publish(&mut self, entries: Vec<(Value, Files)>) {
        let commit = COMMITS[self.releases % COMMITS.len()];
        self.releases += 1;
        let mut listed = Vec::new();
        for (mut entry, files) in entries {
            let kind = entry["kind"].as_str().expect("kind").to_owned();
            let id = entry["id"].as_str().expect("id").to_owned();
            let mut hashes = BTreeMap::new();
            for (path, text) in files {
                let checksum = glib::ChecksumType::Sha256;
                let hash = glib::compute_checksum_for_data(checksum, text.as_bytes());
                hashes.insert(path, hash.expect("hash").to_string());
                let served = format!("/files/{commit}/{kind}s/{id}/{path}");
                self.server.put(served, text);
            }
            entry["files"] = json!(hashes);
            listed.push(entry);
        }
        let index = json!({"schema_version": 1, "commit": commit, "entries": listed});
        self.server.put("/index.json", index.to_string());
    }
}

struct Env {
    root: tempfile::TempDir,
    repository: Repository,
    service: Rc<PluginService>,
    _guard: TestServiceGuard,
}

impl Env {
    fn mount(host: &mut Offscreen) -> Self {
        let root = tempfile::tempdir().expect("temporary directory");
        let plugins = root.path().join("strata/plugins");
        let bundled = root.path().join("strata/bundled");
        fs::create_dir_all(&plugins).expect("plugin directory");
        fs::create_dir_all(&bundled).expect("bundled plugin directory");
        let config = root.path().join("strata/plugins.toml");
        let service = PluginService::new_for_test(plugins, vec![bundled], config, false);
        let guard = install_test_service(Rc::clone(&service));
        let shown = Rc::clone(&service);
        host.runtime().update(move |app, _| {
            app.plugins.swap_service_for_test(shown);
        });
        let server = FileServer::start();
        let dialog = &mut host.app_mut().settings_dialog;
        dialog.extras.source = ExtrasSource::new(
            format!("{}/index.json", server.url),
            format!("{}/files", server.url),
        );
        dialog.extras.cache = IndexCache::new(root.path().join("cache"));
        dialog.extras.loads_unasked = true;
        let providers = &mut dialog.integrations.source;
        providers.catalog = Arc::new(Vec::new);
        providers.root = Some(root.path().join("strata/providers"));
        providers.reload = Some(Rc::new(|_| {}));
        idle(host);
        Self {
            root,
            repository: Repository {
                server,
                releases: 0,
            },
            service,
            _guard: guard,
        }
    }

    /// Another window on the same repository and folders as `first`.
    fn window(&self, first: &Offscreen) -> Offscreen {
        let mut other = Offscreen::new(first.ui(), shell::share_settings(first.app()));
        other.start(Initial::Plain(None));
        let shown = Rc::clone(&self.service);
        other.runtime().update(move |app, _| {
            app.plugins.swap_service_for_test(shown);
        });
        let from = &first.app().settings_dialog;
        let dialog = &mut other.app_mut().settings_dialog;
        dialog.extras.source = from.extras.source.clone();
        dialog.extras.cache = from.extras.cache.clone();
        dialog.extras.loads_unasked = true;
        let providers = &mut dialog.integrations.source;
        providers.catalog = Arc::new(Vec::new);
        providers.root = from.integrations.source.root.clone();
        providers.reload = Some(Rc::new(|_| {}));
        idle(&mut other);
        other
    }

    fn file(&self, path: &str) -> PathBuf {
        self.root.path().join("strata").join(path)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.file(path)).unwrap_or_default()
    }
}

fn plugin(version: &str, capabilities: &[&str]) -> (Value, Files) {
    plugin_named(PLUGIN, version, capabilities)
}

fn plugin_named(id: &str, version: &str, capabilities: &[&str]) -> (Value, Files) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"Words\"\nversion = \"{version}\"\napi_version = 1\n\
         entry = \"init.luau\"\nkinds = [\"preview\"]\ncapabilities = {capabilities:?}\n\
         [preview]\nextensions = [\"words\"]\n"
    );
    let script = format!(
        "-- {version}\nreturn {{ preview = function() return ui.simple_preview({{}}) end }}\n"
    );
    let mut grants = vec!["run"];
    grants.extend(capabilities);
    let entry = json!({
        "kind": "plugin", "id": id, "name": "Words", "description": "Counts words.",
        "version": version, "api_version": 1, "grants": grants, "maintainer": "ada-l",
    });
    let files = Files::from([("manifest.toml", manifest), ("init.luau", script)]);
    (entry, files)
}

fn integration(script: &str) -> (Value, Files) {
    integration_run_by("sh", script)
}

fn integration_run_by(runtime: &str, script: &str) -> (Value, Files) {
    let (entry, mut files) = integration_filed((INTEGRATION, "Demo"), "other", runtime);
    files.insert("demo.sh", script.to_owned());
    (entry, files)
}

/// An integration of the community list, filed under `category`.
fn integration_filed((id, name): (&str, &str), category: &str, runtime: &str) -> (Value, Files) {
    let manifest = format!(
        "schema_version = 1\nid = \"{id}\"\nname = \"{name}\"\ndescription = \"A demo.\"\n\
         category = \"{category}\"\nmaintainer = \"ada-l\"\nruntime = \"{runtime}\"\nentry = \"demo.sh\"\n"
    );
    let entry = json!({
        "kind": "integration", "id": id, "name": name, "description": "A demo.",
        "category": category, "protocol": 1, "runtime": runtime, "maintainer": "ada-l",
    });
    let files = Files::from([("catalog.toml", manifest), ("demo.sh", String::new())]);
    (entry, files)
}

fn mounted(host: &Offscreen, key: &str) -> bool {
    host.elements()
        .iter()
        .any(|element| !element.exiting && element.key.as_deref() == Some(key))
}

fn wait(host: &mut Offscreen, what: &str, ready: impl Fn(&Offscreen) -> bool) {
    assert!(host.run_until(PATIENCE, ready), "{what}");
}

/// Brings `key` into the page and clicks it once it can be.
fn press(host: &mut Offscreen, key: &str) {
    wait(host, key, |host| mounted(host, key) && enabled(host, key));
    let target = key.to_owned();
    host.runtime().update(move |_, tx| {
        tx.scroll_into_view_in(crate::settings_dialog::controls::PAGE_SCROLL, target);
    });
    idle(host);
    click(host, key);
}

/// Presses Return on `key`, as someone without a pointer does.
fn activate(host: &mut Offscreen, key: &str) {
    wait(host, key, |host| mounted(host, key) && enabled(host, key));
    let target = key.to_owned();
    host.runtime().update(move |_, tx| tx.focus(target, true));
    idle(host);
    press_key(host, Key::Enter, Mods::default());
}

fn enabled(host: &Offscreen, key: &str) -> bool {
    let tree = host.tree();
    let nodes = view::all(&tree, &|node| node["key"] == key);
    nodes
        .first()
        .is_some_and(|node| !has_state(node, "disabled"))
}

fn shows(host: &Offscreen, text: &str) -> bool {
    !view::all(&host.tree(), &|node| node["name"] == text).is_empty()
}

fn shows_start(host: &Offscreen, start: &str) -> bool {
    let starts = |node: &Value| {
        node["name"]
            .as_str()
            .is_some_and(|name| name.starts_with(start))
    };
    !view::all(&host.tree(), &starts).is_empty()
}

fn focused(host: &Offscreen) -> Option<String> {
    let mut elements = host.elements().into_iter();
    elements
        .find(|element| !element.exiting && element.focused)
        .and_then(|element| element.key)
}

fn wait_focus(host: &mut Offscreen, key: &str) {
    let arrived = host.run_until(PATIENCE, |host| focused(host).as_deref() == Some(key));
    assert!(arrived, "the keyboard is on {:?}, not {key}", focused(host));
}

fn open(host: &mut Offscreen, page: &str) {
    click(host, "header-settings");
    click(host, &format!("settings-nav-{page}"));
}

#[test]
fn a_plugin_is_installed_off_updated_restored_and_removed() {
    hosted(
        MODULE,
        "a_plugin_is_installed_off_updated_restored_and_removed",
        plugin_lifecycle,
    );
}

fn plugin_lifecycle(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![plugin("1.0.0", &[])]);
    let script = format!("plugins/{PLUGIN}/init.luau");
    let row = format!("settings-plugin-row-{PLUGIN}");
    let select = format!("settings-plugin-select-{PLUGIN}");
    let offered = format!("extras-entry-{PLUGIN}");

    open(&mut host, "plugins");
    wait(&mut host, "listed without being asked", |host| {
        mounted(host, &install_key(PLUGIN))
    });
    assert_ne!(
        focused(&host).as_deref(),
        Some(BROWSE_KEY),
        "nobody pressed the button, so the keyboard is not moved to it"
    );
    activate(&mut host, &install_key(PLUGIN));
    wait(&mut host, "installed", |host| mounted(host, &row));
    wait_focus(&mut host, &select);
    assert!(env.read(&script).starts_with("-- 1.0.0"));
    assert!(!env.service.effective_descriptors()[0].enabled);
    assert!(
        !mounted(&host, &offered),
        "the row that offered it is the row that turns it on"
    );
    press(&mut host, &format!("settings-plugin-enabled-{PLUGIN}"));

    env.repository
        .publish(vec![plugin("1.1.0", &["clipboard"])]);
    press(&mut host, BROWSE_KEY);
    wait(&mut host, "an update is shown", |host| {
        shows(host, &tr("Update available"))
    });
    press(&mut host, &select);
    let asks = "The update asks for new permissions: %{items}. The plugin stays off until you turn it on again.";
    let asks = tr(asks).replace("%{items}", &tr("plugin_capability.clipboard"));
    assert!(shows(&host, &asks));

    fs::write(env.file(&script), "-- mine").expect("edit");
    press(&mut host, &update_key(PLUGIN));
    wait_focus(&mut host, &cancel_key(PLUGIN));
    activate(&mut host, &cancel_key(PLUGIN));
    wait_focus(&mut host, &update_key(PLUGIN));
    assert_eq!(env.read(&script), "-- mine");
    activate(&mut host, &update_key(PLUGIN));
    wait_focus(&mut host, &cancel_key(PLUGIN));
    activate(&mut host, &confirm_key(PLUGIN));
    wait(&mut host, "updated", |host| {
        !mounted(host, &update_key(PLUGIN)) && shows(host, &tr("New permissions"))
    });
    wait_focus(&mut host, &select);
    assert!(env.read(&script).starts_with("-- 1.1.0"));

    activate(&mut host, &restore_key(PLUGIN));
    wait(&mut host, "restored", |host| {
        mounted(host, &update_key(PLUGIN))
    });
    wait_focus(&mut host, &select);
    assert_eq!(env.read(&script), "-- mine");

    activate(&mut host, &remove_key(PLUGIN));
    activate(&mut host, &confirm_key(PLUGIN));
    wait(&mut host, "removed", |host| !mounted(host, &row));
    wait_focus(&mut host, &format!("extras-entry-select-{PLUGIN}"));
    assert!(mounted(&host, &install_key(PLUGIN)), "offered again");
    assert!(!env.file(&format!("plugins/{PLUGIN}")).exists());
    let config = env.service.plugins_config_snapshot();
    assert!(config.plugins[PLUGIN].granted.is_empty());
}

#[test]
fn an_integration_shows_its_command_before_it_is_installed() {
    hosted(
        MODULE,
        "an_integration_shows_its_command_before_it_is_installed",
        integration_lifecycle,
    );
}

fn integration_lifecycle(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![integration("one")]);
    let review = format!("extras-review-{INTEGRATION}");
    // The page downloads the list itself.
    open(&mut host, "integrations");
    activate(&mut host, &install_key(INTEGRATION));
    wait(&mut host, "review", |host| mounted(host, &review));
    wait_focus(&mut host, &cancel_key(INTEGRATION));
    assert!(shows(&host, "sh demo.sh"));
    activate(&mut host, &cancel_key(INTEGRATION));
    wait(&mut host, "cancelled", |host| !mounted(host, &review));
    wait_focus(&mut host, &install_key(INTEGRATION));
    assert!(!env.file("providers").exists());

    press(&mut host, &install_key(INTEGRATION));
    wait_focus(&mut host, &cancel_key(INTEGRATION));
    activate(&mut host, &confirm_key(INTEGRATION));
    wait_focus(&mut host, "integration-demo-enabled");
    assert_eq!(env.read("providers/demo/demo.sh"), "one");
    assert!(!shows(&host, &tr("Bundled")), "not in the bundled catalog");
    press(&mut host, "integration-demo-select");
    let maintainer = tr("Maintained by %{name} on GitHub.").replace("%{name}", "ada-l");
    wait(&mut host, "says where it came from", |host| {
        shows(host, &tr("Installed from the community list")) && shows(host, &maintainer)
    });

    env.repository.publish(vec![integration("two")]);
    let served = format!("/files/{}/integrations/{INTEGRATION}/demo.sh", COMMITS[1]);
    env.repository.server.put(&served, "changed on the way");
    press(&mut host, BROWSE_KEY);
    rust_i18n::set_locale("fr");
    press(&mut host, "integration-demo-update");
    let mismatch = "The downloaded files are not the published ones. Nothing was changed.";
    let refused =
        tr("The change failed: %{error}").replace("%{error}", &error_detail(tr(mismatch)));
    wait(&mut host, "refused", |host| shows(host, &refused));
    assert_eq!(env.read("providers/demo/demo.sh"), "one");
    rust_i18n::set_locale("en");

    env.repository.server.put(served, "two");
    press(&mut host, "integration-demo-update");
    wait(&mut host, "updated", |host| {
        !mounted(host, "integration-demo-update") && mounted(host, "integration-demo-restore")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "two");
    assert!(element_help(&host, "integration-demo-restore").is_some());

    fs::write(env.file("providers/demo/demo.sh"), "mine").expect("edit");
    press(&mut host, "integrations-refresh");
    wait(&mut host, "the edit is seen", |host| {
        let rows = &host.app().settings_dialog.integrations.rows;
        let edited = |status: &Status| matches!(status, Status::Installed { modified: true, .. });
        rows.iter().any(|row| edited(&row.status))
    });
    press(&mut host, "integration-demo-restore");
    press(&mut host, "integration-demo-cancel");
    assert_eq!(env.read("providers/demo/demo.sh"), "mine");
    press(&mut host, "integration-demo-restore");
    press(&mut host, "integration-demo-confirm");
    wait(&mut host, "restored", |host| {
        mounted(host, "integration-demo-update")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "one");
    press(&mut host, "integration-demo-remove");
    wait_focus(&mut host, &install_key(INTEGRATION));
    assert!(!env.file("providers/demo").exists());
}

#[test]
fn what_cannot_be_installed_says_why_and_changes_nothing() {
    hosted(
        MODULE,
        "what_cannot_be_installed_says_why_and_changes_nothing",
        failures,
    );
}

fn failures(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    let (mut newer, files) = plugin("1.0.0", &[]);
    newer["api_version"] = json!(99);
    env.repository.publish(vec![(newer, files)]);
    env.repository.server.put("/index.json.bad", "{");

    let source = host.app().settings_dialog.extras.source.clone();
    let url = env.repository.server.url.clone();
    let broken = ExtrasSource::new(format!("{url}/index.json.bad"), url.as_str());
    host.app_mut().settings_dialog.extras.source = broken.clone();
    open(&mut host, "plugins");
    let unreadable = "The community list could not be read. Try again later or update Strata.";
    wait(&mut host, "unreadable list", |host| {
        shows(host, &tr(unreadable)) && shows(host, &tr("Try again"))
    });

    host.app_mut().settings_dialog.extras.source = source.clone();
    press(&mut host, BROWSE_KEY);
    wait(&mut host, "listed", |host| {
        mounted(host, &install_key(PLUGIN))
    });
    assert!(!enabled(&host, &install_key(PLUGIN)));
    assert!(
        shows(&host, &tr("Update Strata to install this plugin.")),
        "a closed row says why its button cannot be pressed"
    );

    host.app_mut().settings_dialog.extras.source = broken;
    press(&mut host, BROWSE_KEY);
    let kept = join_sentences(
        &tr(unreadable),
        &tr("The list below is from the last download."),
    );
    wait(&mut host, "the last list stays", |host| {
        shows(host, &kept) && mounted(host, &install_key(PLUGIN))
    });
    host.app_mut().settings_dialog.extras.source = source;

    env.repository.publish(vec![plugin("1.0.0", &[])]);
    let served = format!("/files/{}/plugins/{PLUGIN}/init.luau", COMMITS[1]);
    env.repository.server.put(served, "changed on the way");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(PLUGIN));
    let mismatch = "The downloaded files are not the published ones. Nothing was changed.";
    wait(&mut host, "refused", |host| shows(host, &tr(mismatch)));
    assert!(!env.file(&format!("plugins/{PLUGIN}")).exists());

    let absent = "strata-test-absent-runtime";
    env.repository
        .publish(vec![integration_run_by(absent, "one")]);
    click(&mut host, "settings-nav-integrations");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(INTEGRATION));
    let missing = tr("Missing on this computer: %{items}").replace("%{items}", absent);
    wait(&mut host, "says what is missing", |host| {
        shows(host, &missing)
    });
    press(&mut host, &confirm_key(INTEGRATION));
    let failed = tr("The change failed: %{error}").replace("%{error}", absent);
    wait(&mut host, "says why it was not installed", |host| {
        shows_start(host, &failed)
    });
    wait_focus(&mut host, &install_key(INTEGRATION));
    assert!(!env.file("providers/demo").exists());
}

#[test]
fn a_plugin_that_moved_out_of_strata_is_pointed_to_until_installed_or_dismissed() {
    hosted(
        MODULE,
        "a_plugin_that_moved_out_of_strata_is_pointed_to_until_installed_or_dismissed",
        moved_plugins,
    );
}

fn moved_plugins(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    let [(used, name)] = moved::PLUGINS;
    let (entry, files) = plugin_named(used, "1.0.0", &[]);
    let script = files["init.luau"].clone();
    env.repository.publish(vec![(entry, files)]);
    let note = tr(
        "%{name} no longer comes with Strata. To keep using it, install it from the community list.",
    );

    env.service.settle_workers();
    open(&mut host, "plugins");
    assert!(
        !mounted(&host, &dismiss_key(used)),
        "a plugin that was never turned on is not a missing one"
    );
    close(&mut host);

    env.service.set_enabled(used, true);
    env.service
        .set_setting(used, "max_edge".to_owned(), json!(512));
    env.service.settle_workers();
    env.service.set_discovered_for_test(false);
    open(&mut host, "plugins");
    assert!(
        !mounted(&host, &dismiss_key(used)),
        "a plugin that is not found yet is not a missing one"
    );
    env.service.set_discovered_for_test(true);
    wait(&mut host, "says where it went", |host| {
        shows(host, &note.replace("%{name}", &tr(name)))
    });
    activate(&mut host, &dismiss_key(used));
    wait_focus(&mut host, BROWSE_KEY);
    assert!(!mounted(&host, &dismiss_key(used)));
    let config = env.service.plugins_config_snapshot();
    assert_eq!(config.plugins[used].enabled, Some(false));

    env.service.set_enabled(used, true);
    wait(&mut host, "says it again", |host| {
        mounted(host, &dismiss_key(used))
    });
    let served = format!("/files/{}/plugins/{used}/init.luau", COMMITS[0]);
    env.repository.server.put(&served, "changed on the way");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(used));
    let mismatch = "The downloaded files are not the published ones. Nothing was changed.";
    wait(&mut host, "refused", |host| shows(host, &tr(mismatch)));
    assert!(mounted(&host, &dismiss_key(used)), "still not installed");

    env.repository.server.put(served, script);
    press(&mut host, &install_key(used));
    wait(&mut host, "installed", |host| {
        mounted(host, &format!("settings-plugin-row-{used}"))
    });
    assert!(!mounted(&host, &dismiss_key(used)));
    let stored = &env.service.plugins_config_snapshot().plugins[used];
    assert_eq!(stored.enabled, Some(false), "off until it is allowed again");
    assert_eq!(stored.settings["max_edge"], json!(512));
}

#[test]
fn updates_are_announced_once_counted_and_installed_together_or_unasked() {
    hosted(
        MODULE,
        "updates_are_announced_once_counted_and_installed_together_or_unasked",
        update_notices,
    );
}

fn check(host: &mut Offscreen) {
    host.runtime().update(|app, _| updates::check(app));
}

fn close(host: &mut Offscreen) {
    host.runtime().update(|app, _| close_settings(app));
    idle(host);
}

/// Installs the published plugin and integration, and closes Settings.
fn install_both(host: &mut Offscreen) {
    open(host, "plugins");
    press(host, BROWSE_KEY);
    press(host, &install_key(PLUGIN));
    wait(host, "plugin", |host| {
        mounted(host, &format!("settings-plugin-row-{PLUGIN}"))
    });
    click(host, "settings-nav-integrations");
    press(host, &install_key(INTEGRATION));
    press(host, &confirm_key(INTEGRATION));
    wait(host, "integration", |host| {
        mounted(host, &format!("integration-{INTEGRATION}-enabled"))
    });
    close(host);
}

fn update_notices(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    let release = |version| vec![plugin(version, &[]), integration(version)];
    env.repository.publish(release("1.0.0"));
    check(&mut host);
    host.wait(std::time::Duration::from_millis(100));
    assert_eq!(env.repository.server.requests(), [""; 0]);

    install_both(&mut host);

    env.repository.publish(release("1.1.0"));
    check(&mut host);
    wait(&mut host, "announced", |host| mounted(host, EXTRAS_KEY));
    let ready = count("extra_updates", 2);
    assert!(shows(&host, &ready));
    let narrow = |host: &mut Offscreen, to| {
        host.runtime()
            .update(|app, tx| _ = commands::run(app, "toggle-sidebar", On::Focus, tx));
        wait(host, "sidebar", |host| host.app().sidebar.step() == to);
    };
    narrow(&mut host, Step::Rail);
    let pages = list([tr("Plugins"), tr("Integrations")]);
    assert_eq!(
        element_help(&host, EXTRAS_KEY),
        Some(join_sentences(&ready, &pages)),
        "the rail says what the icon is about"
    );
    narrow(&mut host, Step::Hidden);
    narrow(&mut host, Step::Full);
    click(&mut host, EXTRAS_KEY);
    assert!(mounted(&host, "settings-nav-plugins-badge"));
    let left = updates::notice(host.app()).expect("the integration is still new");
    assert_eq!((left.plugins, left.integrations), (0, 1));
    press(&mut host, UPDATE_ALL_KEY);
    wait(&mut host, "plugin updated", |host| {
        !mounted(host, "settings-nav-plugins-badge")
    });
    let script = format!("plugins/{PLUGIN}/init.luau");
    assert!(env.read(&script).starts_with("-- 1.1.0"));
    close(&mut host);
    host.app_mut().settings_dialog.page = PageId::Integrations;
    click(&mut host, "header-settings");
    wait(&mut host, "seen", |host| !mounted(host, EXTRAS_KEY));
    close(&mut host);
    wait(&mut host, "recorded", |_| {
        env.read("../cache/extras-seen-updates.json")
            .contains(INTEGRATION)
    });
    updates::forget();
    check(&mut host);
    wait(&mut host, "found again", |_| {
        updates::count(Page::Integrations) == 1
    });
    idle(&mut host);
    assert!(
        !mounted(&host, EXTRAS_KEY),
        "announced once, not at every start"
    );

    env.repository.publish(release("1.2.0"));
    open(&mut host, "plugins");
    press(&mut host, "settings-plugins-options");
    press(&mut host, "settings-switch-plugins-auto-updates");
    wait(&mut host, "updated unasked", |_| {
        env.read(&script).starts_with("-- 1.2.0")
    });
    wait(&mut host, "the integration waits", |host| {
        mounted(host, "settings-nav-integrations-badge")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "1.0.0");
}

#[test]
fn update_all_says_why_it_failed_and_starts_each_update_once() {
    hosted(
        MODULE,
        "update_all_says_why_it_failed_and_starts_each_update_once",
        update_all_twice_and_refused,
    );
}

fn update_all_twice_and_refused(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    let release = |version| vec![plugin(version, &[]), integration(version)];
    env.repository.publish(release("1.0.0"));
    install_both(&mut host);

    env.repository.publish(release("1.1.0"));
    let served = format!("/files/{}/plugins/{PLUGIN}/init.luau", COMMITS[1]);
    env.repository.server.put(served, "changed on the way");
    check(&mut host);
    wait(&mut host, "announced", |host| mounted(host, EXTRAS_KEY));
    click(&mut host, EXTRAS_KEY);
    activate(&mut host, UPDATE_ALL_KEY);
    let mismatch = "The downloaded files are not the published ones. Nothing was changed.";
    wait(&mut host, "says why", |host| shows(host, &tr(mismatch)));
    wait_focus(&mut host, &update_key(PLUGIN));
    let script = format!("plugins/{PLUGIN}/init.luau");
    assert!(env.read(&script).starts_with("-- 1.0.0"));

    click(&mut host, "settings-nav-integrations");
    wait(&mut host, "offered", |host| mounted(host, UPDATE_ALL_KEY));
    let asked = env.repository.server.requests().len();
    host.runtime().update(|app, tx| {
        updates::update_all(app, Page::Integrations, tx);
        updates::update_all(app, Page::Integrations, tx);
    });
    host.runtime().frame(0.0);
    assert!(!enabled(&host, UPDATE_ALL_KEY), "nothing is left to start");
    wait(&mut host, "integration updated", |host| {
        let changing = &host.app().settings_dialog.integrations.busy;
        changing.is_empty() && !mounted(host, UPDATE_ALL_KEY)
    });
    let files = env.repository.server.requests().len() - asked;
    assert_eq!(files, 2, "each file is downloaded once");
    assert_eq!(env.read("providers/demo/demo.sh"), "1.1.0");
}

#[test]
fn a_list_one_window_reloads_is_the_list_of_every_window() {
    hosted(
        MODULE,
        "a_list_one_window_reloads_is_the_list_of_every_window",
        shared_list,
    );
}

fn shared_list(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![plugin("1.0.0", &[])]);
    open(&mut host, "plugins");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(PLUGIN));
    wait(&mut host, "installed", |host| {
        mounted(host, &format!("settings-plugin-row-{PLUGIN}"))
    });
    let mut other = env.window(&host);
    open(&mut other, "plugins");
    wait(&mut other, "listed as installed", |other| {
        let installed = mounted(other, &format!("settings-plugin-row-{PLUGIN}"));
        shows(other, &tr("Reload list")) && installed && !mounted(other, &install_key(PLUGIN))
    });

    env.repository.publish(vec![plugin("1.1.0", &[])]);
    press(&mut host, BROWSE_KEY);
    wait(&mut host, "counted", |host| {
        mounted(host, "settings-nav-plugins-badge")
    });
    press(&mut other, UPDATE_ALL_KEY);
    let script = format!("plugins/{PLUGIN}/init.luau");
    wait(&mut other, "updated from the other window", |_| {
        env.read(&script).starts_with("-- 1.1.0")
    });
}

#[test]
fn the_list_is_downloaded_only_when_asked_once_checking_for_updates_is_off() {
    hosted(
        MODULE,
        "the_list_is_downloaded_only_when_asked_once_checking_for_updates_is_off",
        asked_for_list,
    );
}

fn asked_for_list(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![plugin("1.0.0", &[])]);
    host.runtime()
        .update(|app, _| shell::saved(app).change(|saved| saved.check_for_updates = false));
    let why = tr(
        "The community list is downloaded only when you ask, because checking for updates automatically is off.",
    );

    open(&mut host, "plugins");
    wait(&mut host, "says why nothing is offered", |host| {
        shows(host, &why) && shows(host, &tr("Load list"))
    });
    click(&mut host, "settings-nav-integrations");
    wait(&mut host, "the other list says it too", |host| {
        shows(host, &why) && shows(host, &tr("Load list"))
    });
    host.wait(std::time::Duration::from_millis(100));
    assert_eq!(
        env.repository.server.requests(),
        [""; 0],
        "only the button asks"
    );

    click(&mut host, "settings-nav-plugins");
    activate(&mut host, BROWSE_KEY);
    wait(&mut host, "listed", |host| {
        mounted(host, &install_key(PLUGIN))
    });
    wait_focus(&mut host, BROWSE_KEY);
    assert!(!shows(&host, &why));
    let asked = env.repository.server.requests().len();
    close(&mut host);

    open(&mut host, "plugins");
    wait(&mut host, "the last download is listed", |host| {
        shows(host, &why) && mounted(host, &install_key(PLUGIN))
    });
    host.wait(std::time::Duration::from_millis(100));
    assert_eq!(env.repository.server.requests().len(), asked);
}

/// A plugin of the community list, filed under `category` and `topics`.
fn filed(id: &str, name: &str, category: &str, topics: &[&str]) -> (Value, Files) {
    let (mut entry, files) = plugin_named(id, "1.0.0", &[]);
    entry["name"] = json!(name);
    entry["category"] = json!(category);
    entry["topics"] = json!(topics);
    (entry, files)
}

/// Puts a plugin in `folder`, which the community list knows nothing about.
fn put_plugin(env: &Env, folder: &str, (id, name): (&str, &str), filing: &str) {
    let directory = env.file(&format!("{folder}/{id}"));
    fs::create_dir_all(&directory).expect("plugin folder");
    let manifest = format!(
        "id = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\napi_version = 1\n\
         entry = \"init.luau\"\nkinds = [\"preview\"]\n{filing}\n\
         [preview]\nextensions = [\"{id}\"]\n"
    );
    fs::write(directory.join("manifest.toml"), manifest).expect("manifest");
    let script = "return { preview = function() return ui.simple_preview({}) end }\n";
    fs::write(directory.join("init.luau"), script).expect("script");
}

/// The plugins or integrations the page lists, from the top.
fn listed(host: &Offscreen) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = host
        .elements()
        .into_iter()
        .filter(|element| !element.exiting)
        .filter_map(|element| {
            let key = element.key.as_deref()?;
            let id = key
                .strip_prefix("settings-plugin-select-")
                .or_else(|| key.strip_prefix("extras-entry-select-"))
                .or_else(|| key.strip_prefix("integration-")?.strip_suffix("-select"))?;
            Some((element.rect[1], id.to_owned()))
        })
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, id)| id).collect()
}

fn wait_listed(host: &mut Offscreen, what: &str, ids: &[&str]) {
    let shown = host.run_until(PATIENCE, |host| listed(host) == ids);
    assert!(shown, "{what}: the page lists {:?}", listed(host));
}

#[test]
fn one_list_holds_every_plugin_and_search_category_topic_and_status_narrow_it() {
    hosted(
        MODULE,
        "one_list_holds_every_plugin_and_search_category_topic_and_status_narrow_it",
        narrowed_list,
    );
}

fn narrowed_list(mut host: Offscreen) {
    const BUNDLED: &str = "strata.branches";
    const LOCAL: &str = "me.tables";
    const SYNC: &str = "ada.sync";
    const LFS: &str = "ada.lfs";
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![
        filed(SYNC, "Sync state", "network", &["syncthing"]),
        filed(LFS, "LFS sizes", "developer", &["git"]),
    ]);
    let developer = "category = \"developer\"\ntopics = [\"git\"]";
    put_plugin(&env, "bundled", (BUNDLED, "Zones of a branch"), developer);
    put_plugin(
        &env,
        "plugins",
        (LOCAL, "Tables"),
        "category = \"documents\"",
    );
    env.service.reload_all();
    env.service.settle_workers();
    env.service.set_enabled(BUNDLED, true);
    env.service.settle_workers();
    let every = [BUNDLED, LFS, SYNC, LOCAL];

    open(&mut host, "plugins");
    wait_listed(&mut host, "what is on leads, the rest is by name", &every);
    wait(&mut host, "says where each came from", |host| {
        shows(host, &tr("Bundled")) && shows(host, &tr("plugin_source.local"))
    });

    click(&mut host, "settings-plugins-search");
    type_text(&mut host, "SYNCTHING");
    wait_listed(&mut host, "a topic is searched too", &[SYNC]);
    click(&mut host, "settings-plugins-search-clear");
    wait_listed(&mut host, "cleared", &every);

    click(&mut host, "settings-plugins-category-developer");
    wait_listed(&mut host, "one category", &[BUNDLED, LFS]);
    click(&mut host, "settings-plugins-category-all");

    click(&mut host, &format!("settings-plugin-select-{BUNDLED}"));
    let bundled =
        tr("Comes with Strata. It is updated with Strata and cannot be removed, only turned off.");
    wait(&mut host, "says why it cannot be removed", |host| {
        shows(host, &bundled)
    });
    assert!(!mounted(&host, &remove_key(BUNDLED)));
    click(&mut host, &format!("settings-plugin-topic-{BUNDLED}-git"));
    wait_listed(&mut host, "one topic", &[BUNDLED, LFS]);
    click(&mut host, "settings-plugins-topic");
    wait_listed(&mut host, "every topic again", &every);

    click(&mut host, "settings-plugins-status-1");
    wait_listed(&mut host, "what is on the disk", &[BUNDLED, LOCAL]);
    click(&mut host, &format!("settings-plugin-select-{LOCAL}"));
    let local = tr("From your plugins folder. Strata never updates or removes it.");
    wait(&mut host, "says whose it is", |host| shows(host, &local));
    assert!(!mounted(&host, &remove_key(LOCAL)));

    click(&mut host, "settings-plugins-status-2");
    wait(&mut host, "nothing to update", |host| {
        listed(host).is_empty() && mounted(host, "settings-plugins-no-match")
    });
}

#[test]
fn one_list_holds_every_integration_and_search_category_and_status_narrow_it() {
    hosted(
        MODULE,
        "one_list_holds_every_integration_and_search_category_and_status_narrow_it",
        narrowed_integrations,
    );
}

fn narrowed_integrations(mut host: Offscreen) {
    const BUNDLED: &str = "phone";
    const LOCAL: &str = "handmade";
    const BOX: &str = "cloudbox";
    let mut env = Env::mount(&mut host);
    env.repository.publish(vec![
        integration("one"),
        integration_filed((BOX, "Cloud Box"), "cloud", "sh"),
    ]);
    let manifest = "schema_version = 1\nid = \"phone\"\nname = \"Phone Link\"\n\
         description = \"Sends files to a phone.\"\ncategory = \"devices\"\n\
         maintainer = \"octocat\"\nruntime = \"sh\"\nentry = \"provider.sh\"\n";
    let files = [("catalog.toml", manifest), ("provider.sh", "#!/bin/sh\n")];
    let files = files.map(|(name, text)| (name.to_owned(), text.as_bytes().to_vec()));
    let bundled = parse(BUNDLED, files.into_iter().collect()).expect("bundled entry");
    let providers = &mut host.app_mut().settings_dialog.integrations.source;
    providers.catalog = Arc::new(move || vec![bundled.clone()]);
    let by_hand = env.file(&format!("providers/{LOCAL}"));
    fs::create_dir_all(&by_hand).expect("provider folder");
    let registration =
        json!({"version": 1, "id": LOCAL, "name": "Zebra Sync", "command": ["/bin/sh"]});
    fs::write(by_hand.join("provider.json"), registration.to_string()).expect("registration");
    let every = [LOCAL, BOX, INTEGRATION, BUNDLED];

    open(&mut host, "integrations");
    wait_listed(
        &mut host,
        "what is installed leads, the rest is by name",
        &every,
    );
    wait(&mut host, "says where each came from", |host| {
        shows(host, &tr("Bundled")) && shows(host, &tr("plugin_source.local"))
    });

    click(&mut host, "integrations-search");
    type_text(&mut host, "SENDS files");
    wait_listed(&mut host, "a description is searched too", &[BUNDLED]);
    click(&mut host, "integrations-search-clear");
    wait_listed(&mut host, "cleared", &every);

    click(&mut host, "integration-filter-cloud");
    wait_listed(&mut host, "one category", &[BOX]);
    click(&mut host, "integration-filter-all");

    click(&mut host, "integrations-status-1");
    wait_listed(&mut host, "what is installed", &[LOCAL]);
    click(&mut host, &format!("integration-{LOCAL}-select"));
    wait(&mut host, "says whose it is", |host| {
        shows(host, &tr("Manually installed"))
    });

    click(&mut host, "integrations-status-2");
    wait(&mut host, "nothing to update", |host| {
        listed(host).is_empty() && mounted(host, "integrations-no-match")
    });
}

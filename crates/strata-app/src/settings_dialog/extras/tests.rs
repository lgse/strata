// SPDX-License-Identifier: MIT

use std::{collections::BTreeMap, fs, path::PathBuf, rc::Rc, sync::Arc};

use serde_json::{Value, json};
use strata_core::i18n::{count, tr};
use strata_desktop::services::extras::{ExtrasSource, IndexCache};
use strata_test_support::FileServer;

use super::{
    BROWSE_KEY, UPDATE_ALL_KEY,
    actions::{cancel_key, confirm_key, install_key, remove_key, restore_key, update_key},
    updates,
};
use crate::{
    host::offscreen::Offscreen,
    plugins::{PluginService, TestServiceGuard, install_test_service},
    settings_dialog::{
        PageId, close_settings,
        tests::{click, element_help, has_state},
    },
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
        fs::create_dir_all(&plugins).expect("plugin directory");
        let config = root.path().join("strata/plugins.toml");
        let service = PluginService::new_for_test(plugins, Vec::new(), config, false);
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

    fn file(&self, path: &str) -> PathBuf {
        self.root.path().join("strata").join(path)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.file(path)).unwrap_or_default()
    }
}

fn plugin(version: &str, capabilities: &[&str]) -> (Value, Files) {
    let manifest = format!(
        "id = \"{PLUGIN}\"\nname = \"Words\"\nversion = \"{version}\"\napi_version = 1\n\
         entry = \"init.luau\"\nkinds = [\"preview\"]\ncapabilities = {capabilities:?}\n\
         [preview]\nextensions = [\"words\"]\n"
    );
    let script = format!(
        "-- {version}\nreturn {{ preview = function() return ui.simple_preview({{}}) end }}\n"
    );
    let mut grants = vec!["run"];
    grants.extend(capabilities);
    let entry = json!({
        "kind": "plugin", "id": PLUGIN, "name": "Words", "description": "Counts words.",
        "version": version, "api_version": 1, "grants": grants, "maintainer": "ada-l",
    });
    let files = Files::from([("manifest.toml", manifest), ("init.luau", script)]);
    (entry, files)
}

fn integration(script: &str) -> (Value, Files) {
    let manifest = format!(
        "schema_version = 1\nid = \"{INTEGRATION}\"\nname = \"Demo\"\ndescription = \"A demo.\"\n\
         category = \"other\"\nmaintainer = \"ada-l\"\nruntime = \"sh\"\nentry = \"demo.sh\"\n"
    );
    let entry = json!({
        "kind": "integration", "id": INTEGRATION, "name": "Demo", "description": "A demo.",
        "category": "other", "protocol": 1, "runtime": "sh",
    });
    let files = Files::from([("catalog.toml", manifest), ("demo.sh", script.to_owned())]);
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

    open(&mut host, "plugins");
    host.wait(std::time::Duration::from_millis(100));
    assert_eq!(
        env.repository.server.requests(),
        [""; 0],
        "only Browse asks"
    );

    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(PLUGIN));
    wait(&mut host, "installed", |host| mounted(host, &row));
    assert!(env.read(&script).starts_with("-- 1.0.0"));
    assert!(!env.service.effective_descriptors()[0].enabled);
    wait(&mut host, "says how to use it", |host| {
        shows(host, &tr("Turn it on in the list above to use it."))
    });
    press(&mut host, &format!("settings-plugin-enabled-{PLUGIN}"));

    env.repository
        .publish(vec![plugin("1.1.0", &["clipboard"])]);
    press(&mut host, BROWSE_KEY);
    wait(&mut host, "an update is shown", |host| {
        shows(host, &tr("Update available"))
    });
    press(&mut host, &format!("settings-plugin-select-{PLUGIN}"));
    let asks = "The update asks for new permissions: %{items}. The plugin stays off until you turn it on again.";
    let asks = tr(asks).replace("%{items}", &tr("plugin_capability.clipboard"));
    assert!(shows(&host, &asks));

    fs::write(env.file(&script), "-- mine").expect("edit");
    press(&mut host, &update_key(PLUGIN));
    press(&mut host, &cancel_key(PLUGIN));
    assert_eq!(env.read(&script), "-- mine");
    press(&mut host, &update_key(PLUGIN));
    press(&mut host, &confirm_key(PLUGIN));
    wait(&mut host, "updated", |host| {
        !mounted(host, &update_key(PLUGIN)) && shows(host, &tr("New permissions"))
    });
    assert!(env.read(&script).starts_with("-- 1.1.0"));

    press(&mut host, &restore_key(PLUGIN));
    wait(&mut host, "restored", |host| {
        mounted(host, &update_key(PLUGIN))
    });
    assert_eq!(env.read(&script), "-- mine");

    press(&mut host, &remove_key(PLUGIN));
    press(&mut host, &confirm_key(PLUGIN));
    wait(&mut host, "removed", |host| !mounted(host, &row));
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
    let row = format!("integration-{INTEGRATION}");

    open(&mut host, "integrations");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(INTEGRATION));
    wait(&mut host, "review", |host| mounted(host, &review));
    assert!(shows(&host, "sh demo.sh"));
    press(&mut host, &cancel_key(INTEGRATION));
    wait(&mut host, "cancelled", |host| !mounted(host, &review));
    assert!(!env.file("providers").exists());

    press(&mut host, &install_key(INTEGRATION));
    press(&mut host, &confirm_key(INTEGRATION));
    wait(&mut host, "installed", |host| mounted(host, &row));
    assert_eq!(env.read("providers/demo/demo.sh"), "one");
    assert!(shows(&host, &tr("Installed from the community list")));
    assert!(
        !mounted(&host, "integration-demo-card"),
        "not in the bundled catalog"
    );

    env.repository.publish(vec![integration("two")]);
    press(&mut host, BROWSE_KEY);
    press(&mut host, "integration-demo-update");
    wait(&mut host, "updated", |host| {
        !mounted(host, "integration-demo-update") && mounted(host, "integration-demo-restore")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "two");
    assert!(element_help(&host, "integration-demo-restore").is_some());

    press(&mut host, "integration-demo-restore");
    wait(&mut host, "restored", |host| {
        mounted(host, "integration-demo-update")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "one");
    press(&mut host, "integration-demo-remove");
    wait(&mut host, "removed", |host| !mounted(host, &row));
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

    open(&mut host, "plugins");
    let source = host.app().settings_dialog.extras.source.clone();
    let url = &env.repository.server.url;
    host.app_mut().settings_dialog.extras.source =
        ExtrasSource::new(format!("{url}/index.json.bad"), url.as_str());
    press(&mut host, BROWSE_KEY);
    let unreadable = "The community list could not be read. Try again later or update Strata.";
    wait(&mut host, "unreadable list", |host| {
        shows(host, &tr(unreadable))
    });

    host.app_mut().settings_dialog.extras.source = source;
    press(&mut host, BROWSE_KEY);
    wait(&mut host, "listed", |host| {
        mounted(host, &install_key(PLUGIN))
    });
    assert!(!enabled(&host, &install_key(PLUGIN)));
    assert!(shows(&host, &tr("Update Strata to install this plugin.")));

    env.repository.publish(vec![plugin("1.0.0", &[])]);
    let served = format!("/files/{}/plugins/{PLUGIN}/init.luau", COMMITS[1]);
    env.repository.server.put(served, "changed on the way");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(PLUGIN));
    let mismatch = "The downloaded files are not the published ones. Nothing was changed.";
    wait(&mut host, "refused", |host| shows(host, &tr(mismatch)));
    assert!(!env.file(&format!("plugins/{PLUGIN}")).exists());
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

fn update_notices(mut host: Offscreen) {
    let mut env = Env::mount(&mut host);
    let release = |version| vec![plugin(version, &[]), integration(version)];
    env.repository.publish(release("1.0.0"));
    check(&mut host);
    host.wait(std::time::Duration::from_millis(100));
    assert_eq!(env.repository.server.requests(), [""; 0]);

    open(&mut host, "plugins");
    press(&mut host, BROWSE_KEY);
    press(&mut host, &install_key(PLUGIN));
    wait(&mut host, "plugin", |host| {
        mounted(host, &format!("settings-plugin-row-{PLUGIN}"))
    });
    click(&mut host, "settings-nav-integrations");
    press(&mut host, &install_key(INTEGRATION));
    press(&mut host, &confirm_key(INTEGRATION));
    wait(&mut host, "integration", |host| {
        mounted(host, &format!("integration-{INTEGRATION}"))
    });
    close(&mut host);

    env.repository.publish(release("1.1.0"));
    check(&mut host);
    wait(&mut host, "announced", |host| mounted(host, EXTRAS_KEY));
    assert!(shows(&host, &count("extra_updates", 2)));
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
    check(&mut host);
    host.wait(std::time::Duration::from_millis(200));
    assert!(!mounted(&host, EXTRAS_KEY), "only announced once");

    env.repository.publish(release("1.2.0"));
    open(&mut host, "plugins");
    press(&mut host, "settings-switch-plugins-auto-updates");
    wait(&mut host, "updated unasked", |_| {
        env.read(&script).starts_with("-- 1.2.0")
    });
    wait(&mut host, "the integration waits", |host| {
        mounted(host, "settings-nav-integrations-badge")
    });
    assert_eq!(env.read("providers/demo/demo.sh"), "1.0.0");
}

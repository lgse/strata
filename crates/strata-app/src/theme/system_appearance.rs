// SPDX-License-Identifier: MIT

//! Follows the desktop light/dark preference through the XDG Settings portal
//! (`org.freedesktop.portal.Settings`), with GNOME GSettings as a fallback.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gio::prelude::*;
#[cfg(not(test))]
use glib::variant::ToVariant;
use rune::Tx;

use crate::{App, slots::WeakLater};

const GNOME_INTERFACE_SCHEMA: &str = "org.gnome.desktop.interface";
const GNOME_COLOR_SCHEME_KEY: &str = "color-scheme";

#[cfg(not(test))]
const PORTAL_BUS: &str = "org.freedesktop.portal.Desktop";
#[cfg(not(test))]
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
#[cfg(not(test))]
const PORTAL_SETTINGS_IFACE: &str = "org.freedesktop.portal.Settings";
#[cfg(not(test))]
const PORTAL_SETTING_CHANGED_SIGNAL: &str = "SettingChanged";
const PORTAL_APPEARANCE_NAMESPACE: &str = "org.freedesktop.appearance";
const PORTAL_COLOR_SCHEME_KEY: &str = "color-scheme";

#[cfg(not(test))]
const PORTAL_STARTUP_TIMEOUT_MSEC: i32 = 250;
#[cfg(not(test))]
const PORTAL_PROBE_TIMEOUT_MSEC: i32 = 10_000;

/// Desktop preference reported by `org.freedesktop.appearance` `color-scheme`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ColorScheme {
    NoPreference,
    PreferDark,
    PreferLight,
}

impl ColorScheme {
    /// Decodes the XDG Settings portal `u32` value (`1` = dark, `2` = light, `0`/other = no preference).
    pub(crate) const fn from_portal(value: u32) -> Self {
        match value {
            1 => Self::PreferDark,
            2 => Self::PreferLight,
            _ => Self::NoPreference,
        }
    }
}

/// Lifecycle of the XDG Settings portal appearance source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortalAvailability {
    Probing,
    Available,
    Unavailable,
}

#[cfg(not(test))]
enum PortalReadError {
    TimedOut,
    Unavailable,
}

struct Inner {
    gnome_settings: Option<gio::Settings>,
    gnome_dark: bool,
    portal: PortalAvailability,
    portal_scheme: Option<ColorScheme>,
    #[cfg(not(test))]
    portal_subscription: Option<gio::SignalSubscription>,
    listeners: Vec<(u64, WeakLater<App>)>,
    next_listener_id: u64,
}

impl Inner {
    fn is_available(&self) -> bool {
        self.portal != PortalAvailability::Unavailable || self.gnome_settings.is_some()
    }

    fn prefers_dark(&self) -> Option<bool> {
        match self.portal_scheme {
            Some(ColorScheme::PreferDark) => Some(true),
            Some(ColorScheme::PreferLight) => Some(false),
            Some(ColorScheme::NoPreference) => Some(self.gnome_dark),
            None => self.gnome_settings.is_some().then_some(self.gnome_dark),
        }
    }

    fn snapshot(&self) -> (Option<bool>, bool) {
        (self.prefers_dark(), self.is_available())
    }

    fn live_listeners(&mut self) -> Vec<crate::slots::Later<App>> {
        self.listeners.retain(|(_, later)| later.is_live());
        self.listeners
            .iter()
            .filter_map(|(_, later)| later.upgrade())
            .collect()
    }
}

/// Unregisters a window from live system appearance updates when dropped.
pub(crate) struct SystemAppearanceGuard {
    inner: Weak<RefCell<Inner>>,
    id: u64,
}

impl Drop for SystemAppearanceGuard {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade()
            && let Ok(mut state) = inner.try_borrow_mut()
        {
            state.listeners.retain(|(id, _)| *id != self.id);
        }
    }
}

/// Shared handle to the desktop light/dark preference and live change watchers.
#[derive(Clone)]
pub(crate) struct SystemAppearance {
    inner: Rc<RefCell<Inner>>,
}

impl SystemAppearance {
    pub(crate) fn load() -> Self {
        let gnome_settings = gnome_interface_settings();
        let gnome_dark = gnome_settings.as_ref().is_some_and(gnome_prefers_dark);
        let inner = Rc::new(RefCell::new(Inner {
            gnome_settings,
            gnome_dark,
            portal: PortalAvailability::Probing,
            portal_scheme: None,
            #[cfg(not(test))]
            portal_subscription: None,
            listeners: Vec::new(),
            next_listener_id: 1,
        }));
        install_gnome_watch(&inner);
        #[cfg(not(test))]
        connect_portal(&inner);
        Self { inner }
    }

    /// Registers a window's queue to follow live system appearance changes until the guard drops.
    pub(crate) fn listen(&self, later: WeakLater<App>) -> SystemAppearanceGuard {
        let mut state = self.inner.borrow_mut();
        state
            .listeners
            .retain(|(_, held)| held.is_live() && !held.same_as(&later));
        let id = state.next_listener_id;
        state.next_listener_id += 1;
        state.listeners.push((id, later));
        SystemAppearanceGuard {
            inner: Rc::downgrade(&self.inner),
            id,
        }
    }

    pub(crate) fn is_available(&self) -> bool {
        self.inner.borrow().is_available()
    }

    pub(crate) fn prefers_dark(&self) -> Option<bool> {
        self.inner.borrow().prefers_dark()
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        gnome_settings: Option<gio::Settings>,
        gnome_dark: bool,
        portal: PortalAvailability,
        portal_scheme: Option<ColorScheme>,
    ) -> Self {
        let inner = Rc::new(RefCell::new(Inner {
            gnome_settings,
            gnome_dark,
            portal,
            portal_scheme,
            listeners: Vec::new(),
            next_listener_id: 1,
        }));
        install_gnome_watch(&inner);
        Self { inner }
    }

    #[cfg(test)]
    pub(crate) fn has_gnome_settings(&self) -> bool {
        self.inner.borrow().gnome_settings.is_some()
    }

    #[cfg(test)]
    pub(crate) fn set_portal_scheme(&self, scheme: ColorScheme) {
        apply_portal_scheme(&self.inner, scheme);
    }

    #[cfg(test)]
    pub(crate) fn set_portal_unavailable(&self) {
        apply_portal_unavailable(&self.inner);
    }

    #[cfg(test)]
    pub(crate) fn set_gnome_dark(&self, dark: bool) {
        apply_gnome_dark(&self.inner, dark);
    }

    #[cfg(test)]
    pub(crate) fn apply_probe_result(&self, result: Option<ColorScheme>) {
        apply_async_probe_result(&self.inner, result);
    }

    #[cfg(test)]
    pub(crate) fn listener_count(&self) -> usize {
        self.inner
            .borrow()
            .listeners
            .iter()
            .filter(|(_, later)| later.is_live())
            .count()
    }
}

fn install_gnome_watch(inner: &Rc<RefCell<Inner>>) {
    let settings = inner.borrow().gnome_settings.clone();
    let Some(settings) = settings else {
        return;
    };
    let weak = Rc::downgrade(inner);
    settings.connect_changed(Some(GNOME_COLOR_SCHEME_KEY), move |settings, _| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        apply_gnome_dark(&inner, gnome_prefers_dark(settings));
    });
}

fn gnome_interface_settings() -> Option<gio::Settings> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup(GNOME_INTERFACE_SCHEMA, true)?;
    if !schema.has_key(GNOME_COLOR_SCHEME_KEY) {
        return None;
    }
    Some(gio::Settings::new_full(
        &schema,
        None::<&gio::SettingsBackend>,
        None,
    ))
}

fn gnome_prefers_dark(settings: &gio::Settings) -> bool {
    settings.string(GNOME_COLOR_SCHEME_KEY) == "prefer-dark"
}

fn apply_change(inner: &Rc<RefCell<Inner>>, update: impl FnOnce(&mut Inner)) {
    let (dark_changed, availability_changed, targets) = {
        let mut state = inner.borrow_mut();
        let (before_dark, before_avail) = state.snapshot();
        update(&mut state);
        let (after_dark, after_avail) = state.snapshot();
        let dark_changed = before_dark != after_dark;
        let availability_changed = before_avail != after_avail;
        if !dark_changed && !availability_changed {
            return;
        }
        (dark_changed, availability_changed, state.live_listeners())
    };
    for later in targets {
        later.then(move |app: &mut App, tx: &mut Tx| {
            let follow_look = dark_changed && crate::shell::preferences(app).mode == "system";
            if follow_look {
                crate::shell::follow_look_tx(app, tx);
            }
            follow_look || (availability_changed && app.settings_dialog.is_open())
        });
    }
    crate::host::windowed::wake_pending();
}

fn apply_gnome_dark(inner: &Rc<RefCell<Inner>>, dark: bool) {
    apply_change(inner, |state| {
        state.gnome_dark = dark;
    });
}

fn apply_portal_scheme(inner: &Rc<RefCell<Inner>>, scheme: ColorScheme) {
    apply_change(inner, |state| {
        state.portal = PortalAvailability::Available;
        state.portal_scheme = Some(scheme);
    });
}

fn apply_portal_unavailable(inner: &Rc<RefCell<Inner>>) {
    apply_change(inner, |state| {
        state.portal = PortalAvailability::Unavailable;
        state.portal_scheme = None;
        #[cfg(not(test))]
        {
            state.portal_subscription = None;
        }
    });
}

fn apply_async_probe_result(inner: &Rc<RefCell<Inner>>, result: Option<ColorScheme>) {
    // A SettingChanged signal that arrived while the probe was in flight is newer.
    if inner.borrow().portal != PortalAvailability::Probing {
        return;
    }
    match result {
        Some(scheme) => apply_portal_scheme(inner, scheme),
        None => apply_portal_unavailable(inner),
    }
}

/// Decodes a `ReadOne` `(v)` or legacy `Read` `(vv)` reply into a [`ColorScheme`].
pub(super) fn parse_read_reply(reply: &glib::Variant) -> Option<ColorScheme> {
    let (value,) = reply.get::<(glib::Variant,)>()?;
    unwrap_u32_variant(&value).map(ColorScheme::from_portal)
}

/// Decodes a `SettingChanged` `(ssv)` signal if it names `org.freedesktop.appearance` `color-scheme`.
pub(super) fn parse_setting_changed(parameters: &glib::Variant) -> Option<ColorScheme> {
    let (namespace, key, value) = parameters.get::<(String, String, glib::Variant)>()?;
    if namespace != PORTAL_APPEARANCE_NAMESPACE || key != PORTAL_COLOR_SCHEME_KEY {
        return None;
    }
    unwrap_u32_variant(&value).map(ColorScheme::from_portal)
}

fn unwrap_u32_variant(variant: &glib::Variant) -> Option<u32> {
    let mut current = variant.clone();
    for _ in 0..4 {
        if let Some(value) = current.get::<u32>() {
            return Some(value);
        }
        if !current.is_type(glib::VariantTy::VARIANT) {
            return None;
        }
        current = current.as_variant()?;
    }
    current.get::<u32>()
}

#[cfg(not(test))]
fn connect_portal(inner: &Rc<RefCell<Inner>>) {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        inner.borrow_mut().portal = PortalAvailability::Unavailable;
        return;
    };
    // Subscribe before the initial read so a change between the two is never missed.
    let subscription = subscribe_setting_changed(&connection, Rc::downgrade(inner));
    inner.borrow_mut().portal_subscription = Some(subscription);
    match read_portal_color_scheme_sync(&connection, PORTAL_STARTUP_TIMEOUT_MSEC) {
        Ok(scheme) => {
            let mut state = inner.borrow_mut();
            state.portal = PortalAvailability::Available;
            state.portal_scheme = Some(scheme);
        }
        Err(PortalReadError::Unavailable) => {
            let mut state = inner.borrow_mut();
            state.portal = PortalAvailability::Unavailable;
            state.portal_subscription = None;
        }
        Err(PortalReadError::TimedOut) => {
            spawn_portal_probe(connection, Rc::downgrade(inner));
        }
    }
}

#[cfg(not(test))]
fn subscribe_setting_changed(
    connection: &gio::DBusConnection,
    weak: Weak<RefCell<Inner>>,
) -> gio::SignalSubscription {
    connection.subscribe_to_signal(
        Some(PORTAL_BUS),
        Some(PORTAL_SETTINGS_IFACE),
        Some(PORTAL_SETTING_CHANGED_SIGNAL),
        Some(PORTAL_PATH),
        Some(PORTAL_APPEARANCE_NAMESPACE),
        gio::DBusSignalFlags::NONE,
        move |signal| {
            let Some(scheme) = parse_setting_changed(signal.parameters) else {
                return;
            };
            let Some(inner) = weak.upgrade() else {
                return;
            };
            apply_portal_scheme(&inner, scheme);
        },
    )
}

#[cfg(not(test))]
fn spawn_portal_probe(connection: gio::DBusConnection, weak: Weak<RefCell<Inner>>) {
    glib::MainContext::default().spawn_local(async move {
        let scheme = read_portal_color_scheme_async(&connection, PORTAL_PROBE_TIMEOUT_MSEC)
            .await
            .ok();
        let Some(inner) = weak.upgrade() else {
            return;
        };
        apply_async_probe_result(&inner, scheme);
    });
}

#[cfg(not(test))]
fn read_portal_color_scheme_sync(
    connection: &gio::DBusConnection,
    timeout_msec: i32,
) -> Result<ColorScheme, PortalReadError> {
    let params = (PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY).to_variant();
    match call_settings_sync(connection, "ReadOne", &params, timeout_msec) {
        Ok(reply) => parse_read_reply(&reply).ok_or(PortalReadError::Unavailable),
        Err(first) if is_dbus_timeout(&first) => Err(PortalReadError::TimedOut),
        Err(first) if is_portal_service_unavailable(&first) => Err(PortalReadError::Unavailable),
        Err(_) => match call_settings_sync(connection, "Read", &params, timeout_msec) {
            Ok(reply) => parse_read_reply(&reply).ok_or(PortalReadError::Unavailable),
            Err(second) if is_dbus_timeout(&second) => Err(PortalReadError::TimedOut),
            Err(_) => Err(PortalReadError::Unavailable),
        },
    }
}

#[cfg(not(test))]
async fn read_portal_color_scheme_async(
    connection: &gio::DBusConnection,
    timeout_msec: i32,
) -> Result<ColorScheme, PortalReadError> {
    let params = (PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY).to_variant();
    match call_settings_async(connection, "ReadOne", &params, timeout_msec).await {
        Ok(reply) => parse_read_reply(&reply).ok_or(PortalReadError::Unavailable),
        Err(first) if is_portal_service_unavailable(&first) => Err(PortalReadError::Unavailable),
        Err(_) => match call_settings_async(connection, "Read", &params, timeout_msec).await {
            Ok(reply) => parse_read_reply(&reply).ok_or(PortalReadError::Unavailable),
            Err(_) => Err(PortalReadError::Unavailable),
        },
    }
}

#[cfg(not(test))]
fn call_settings_sync(
    connection: &gio::DBusConnection,
    method: &str,
    params: &glib::Variant,
    timeout_msec: i32,
) -> Result<glib::Variant, glib::Error> {
    connection.call_sync(
        Some(PORTAL_BUS),
        PORTAL_PATH,
        PORTAL_SETTINGS_IFACE,
        method,
        Some(params),
        None,
        gio::DBusCallFlags::NONE,
        timeout_msec,
        gio::Cancellable::NONE,
    )
}

#[cfg(not(test))]
async fn call_settings_async(
    connection: &gio::DBusConnection,
    method: &str,
    params: &glib::Variant,
    timeout_msec: i32,
) -> Result<glib::Variant, glib::Error> {
    connection
        .call_future(
            Some(PORTAL_BUS),
            PORTAL_PATH,
            PORTAL_SETTINGS_IFACE,
            method,
            Some(params),
            None,
            gio::DBusCallFlags::NONE,
            timeout_msec,
        )
        .await
}

#[cfg(not(test))]
fn is_dbus_timeout(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::TimedOut)
        || matches!(
            gio::DBusError::remote_error(error).as_deref(),
            Some("org.freedesktop.DBus.Error.Timeout" | "org.freedesktop.DBus.Error.NoReply")
        )
}

#[cfg(not(test))]
fn is_portal_service_unavailable(error: &glib::Error) -> bool {
    matches!(
        gio::DBusError::remote_error(error).as_deref(),
        Some(
            "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.Spawn.ExecFailed"
                | "org.freedesktop.DBus.Error.Spawn.ForkFailed"
                | "org.freedesktop.DBus.Error.Spawn.ChildExited"
                | "org.freedesktop.DBus.Error.Spawn.ChildSignaled"
                | "org.freedesktop.DBus.Error.Spawn.Failed"
                | "org.freedesktop.DBus.Error.Spawn.ServiceNotFound"
        )
    )
}

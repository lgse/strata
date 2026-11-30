// SPDX-License-Identifier: MIT

//! Follows the desktop light/dark preference through the XDG Settings portal
//! (`org.freedesktop.portal.Settings`), with GNOME GSettings as a fallback, and
//! watches GNOME GSettings `enable-animations` live (alongside Rune's portal
//! `reduced-motion` / `enable-animations` tracking via `Cx::system_reduced_motion`).

#[cfg(not(test))]
use std::time::{Duration, Instant};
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
const GNOME_ENABLE_ANIMATIONS_KEY: &str = "enable-animations";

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
const PORTAL_STARTUP_BUDGET: Duration = Duration::from_millis(500);
#[cfg(not(test))]
const PORTAL_PROBE_TIMEOUT_MSEC: i32 = 10_000;

thread_local! {
    /// Process-wide desktop appearance monitor shared by all windows and portal choosers.
    static SHARED_APPEARANCE: RefCell<Weak<RefCell<Inner>>> = const { RefCell::new(Weak::new()) };
}

/// How initial XDG Settings portal discovery runs when creating the shared monitor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartupMode {
    /// Wait up to [`PORTAL_STARTUP_BUDGET`] total so `mode = "system"` starts in the right palette.
    WaitForInitial,
    /// Connect, subscribe, and probe asynchronously without blocking the UI thread.
    AsyncOnly,
}

impl StartupMode {
    pub(crate) fn from_saved_mode(mode: &str, async_only: bool) -> Self {
        if !async_only && mode == "system" {
            Self::WaitForInitial
        } else {
            Self::AsyncOnly
        }
    }
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PortalReadError {
    TimedOut,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReadStep {
    Done(Result<ColorScheme, PortalReadError>),
    TryLegacyRead,
}

struct Inner {
    gnome_settings: Option<gio::Settings>,
    gnome_has_color_scheme: bool,
    gnome_has_enable_animations: bool,
    gnome_dark: bool,
    gnome_enable_animations: bool,
    portal: PortalAvailability,
    portal_scheme: Option<ColorScheme>,
    #[cfg(not(test))]
    portal_subscription: Option<gio::SignalSubscription>,
    #[cfg(test)]
    startup_mode: StartupMode,
    listeners: Vec<(u64, WeakLater<App>)>,
    next_listener_id: u64,
}

impl Inner {
    fn is_available(&self) -> bool {
        self.portal != PortalAvailability::Unavailable || self.gnome_has_color_scheme
    }

    fn prefers_dark(&self) -> Option<bool> {
        match self.portal_scheme {
            Some(ColorScheme::PreferDark) => Some(true),
            Some(ColorScheme::PreferLight) => Some(false),
            Some(ColorScheme::NoPreference) => Some(self.gnome_dark),
            None => self.gnome_has_color_scheme.then_some(self.gnome_dark),
        }
    }

    fn animations_enabled(&self) -> bool {
        self.gnome_enable_animations
    }

    fn snapshot(&self) -> (Option<bool>, bool, bool) {
        (
            self.prefers_dark(),
            self.is_available(),
            self.animations_enabled(),
        )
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
    /// Returns the process-shared desktop appearance monitor, starting it on first use.
    pub(crate) fn load(startup: StartupMode) -> Self {
        if let Some(existing) = Self::current() {
            return existing;
        }
        let inner = Self::create_inner(startup);
        SHARED_APPEARANCE.with(|cell| {
            *cell.borrow_mut() = Rc::downgrade(&inner);
        });
        install_gnome_watch(&inner);
        #[cfg(not(test))]
        connect_portal(&inner, startup);
        Self { inner }
    }

    /// Returns the active process-shared monitor if any window or chooser currently holds it.
    pub(crate) fn current() -> Option<Self> {
        SHARED_APPEARANCE.with(|cell| cell.borrow().upgrade().map(|inner| Self { inner }))
    }

    fn create_inner(startup: StartupMode) -> Rc<RefCell<Inner>> {
        let gnome = gnome_interface_settings();
        let (
            gnome_settings,
            gnome_has_color_scheme,
            gnome_has_enable_animations,
            gnome_dark,
            gnome_enable_animations,
        ) = match gnome {
            Some(gnome) => {
                let dark = gnome.has_color_scheme && gnome_prefers_dark(&gnome.settings);
                let animations =
                    !gnome.has_enable_animations || gnome_enables_animations(&gnome.settings);
                (
                    Some(gnome.settings),
                    gnome.has_color_scheme,
                    gnome.has_enable_animations,
                    dark,
                    animations,
                )
            }
            None => (None, false, false, false, true),
        };
        #[cfg(not(test))]
        let _ = startup;
        Rc::new(RefCell::new(Inner {
            gnome_settings,
            gnome_has_color_scheme,
            gnome_has_enable_animations,
            gnome_dark,
            gnome_enable_animations,
            portal: PortalAvailability::Probing,
            portal_scheme: None,
            #[cfg(not(test))]
            portal_subscription: None,
            #[cfg(test)]
            startup_mode: startup,
            listeners: Vec::new(),
            next_listener_id: 1,
        }))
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

    pub(crate) fn animations_enabled(&self) -> bool {
        self.inner.borrow().animations_enabled()
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        gnome_settings: Option<gio::Settings>,
        gnome_dark: bool,
        portal: PortalAvailability,
        portal_scheme: Option<ColorScheme>,
    ) -> Self {
        let gnome_has_color_scheme = gnome_settings.is_some();
        let inner = Rc::new(RefCell::new(Inner {
            gnome_settings,
            gnome_has_color_scheme,
            gnome_has_enable_animations: false,
            gnome_dark,
            gnome_enable_animations: true,
            portal,
            portal_scheme,
            startup_mode: StartupMode::AsyncOnly,
            listeners: Vec::new(),
            next_listener_id: 1,
        }));
        install_gnome_watch(&inner);
        Self { inner }
    }

    #[cfg(test)]
    pub(crate) fn startup_mode(&self) -> StartupMode {
        self.inner.borrow().startup_mode
    }

    #[cfg(test)]
    pub(crate) fn same_instance(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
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
    pub(crate) fn set_gnome_animations(&self, enabled: bool) {
        apply_gnome_animations(&self.inner, enabled);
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

struct GnomeInterface {
    settings: gio::Settings,
    has_color_scheme: bool,
    has_enable_animations: bool,
}

fn install_gnome_watch(inner: &Rc<RefCell<Inner>>) {
    let (settings, has_color_scheme, has_enable_animations) = {
        let state = inner.borrow();
        (
            state.gnome_settings.clone(),
            state.gnome_has_color_scheme,
            state.gnome_has_enable_animations,
        )
    };
    let Some(settings) = settings else {
        return;
    };
    if has_color_scheme {
        let weak = Rc::downgrade(inner);
        settings.connect_changed(Some(GNOME_COLOR_SCHEME_KEY), move |settings, _| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            apply_gnome_dark(&inner, gnome_prefers_dark(settings));
        });
    }
    if has_enable_animations {
        let weak = Rc::downgrade(inner);
        settings.connect_changed(Some(GNOME_ENABLE_ANIMATIONS_KEY), move |settings, _| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            apply_gnome_animations(&inner, gnome_enables_animations(settings));
        });
    }
}

fn gnome_interface_settings() -> Option<GnomeInterface> {
    let source = gio::SettingsSchemaSource::default()?;
    let schema = source.lookup(GNOME_INTERFACE_SCHEMA, true)?;
    let has_color_scheme = schema.has_key(GNOME_COLOR_SCHEME_KEY);
    let has_enable_animations = schema.has_key(GNOME_ENABLE_ANIMATIONS_KEY);
    if !has_color_scheme && !has_enable_animations {
        return None;
    }
    Some(GnomeInterface {
        settings: gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None),
        has_color_scheme,
        has_enable_animations,
    })
}

fn gnome_prefers_dark(settings: &gio::Settings) -> bool {
    settings.string(GNOME_COLOR_SCHEME_KEY) == "prefer-dark"
}

fn gnome_enables_animations(settings: &gio::Settings) -> bool {
    settings.boolean(GNOME_ENABLE_ANIMATIONS_KEY)
}

fn apply_change(inner: &Rc<RefCell<Inner>>, update: impl FnOnce(&mut Inner)) {
    let (dark_changed, availability_changed, animations_changed, targets) = {
        let mut state = inner.borrow_mut();
        let (before_dark, before_avail, before_anim) = state.snapshot();
        update(&mut state);
        let (after_dark, after_avail, after_anim) = state.snapshot();
        let dark_changed = before_dark != after_dark;
        let availability_changed = before_avail != after_avail;
        let animations_changed = before_anim != after_anim;
        if !dark_changed && !availability_changed && !animations_changed {
            return;
        }
        (
            dark_changed,
            availability_changed,
            animations_changed,
            state.live_listeners(),
        )
    };
    for later in targets {
        later.then(move |app: &mut App, tx: &mut Tx| {
            let follow_look = animations_changed
                || (dark_changed && crate::shell::preferences(app).mode == "system");
            if follow_look {
                crate::shell::follow_look_tx(app, tx);
            }
            follow_look || (availability_changed && app.settings_dialog.is_open())
        });
    }
    crate::host::queues::wake_pending();
}

fn apply_gnome_dark(inner: &Rc<RefCell<Inner>>, dark: bool) {
    apply_change(inner, |state| {
        state.gnome_dark = dark;
    });
}

fn apply_gnome_animations(inner: &Rc<RefCell<Inner>>, enabled: bool) {
    apply_change(inner, |state| {
        state.gnome_enable_animations = enabled;
    });
}

fn apply_portal_scheme(inner: &Rc<RefCell<Inner>>, scheme: ColorScheme) {
    apply_change(inner, |state| {
        state.portal = PortalAvailability::Available;
        state.portal_scheme = Some(scheme);
    });
}

fn apply_portal_unavailable(inner: &Rc<RefCell<Inner>>) {
    // Keep `portal_subscription` alive so Strata recovers live if the portal starts later.
    apply_change(inner, |state| {
        state.portal = PortalAvailability::Unavailable;
        state.portal_scheme = None;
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

fn decode_color_scheme(reply: Option<glib::Variant>) -> Result<ColorScheme, PortalReadError> {
    reply
        .as_ref()
        .and_then(parse_read_reply)
        .ok_or(PortalReadError::Unavailable)
}

pub(super) fn classify_read_one(result: Result<Option<glib::Variant>, glib::Error>) -> ReadStep {
    match result {
        Ok(reply) => ReadStep::Done(decode_color_scheme(reply)),
        Err(error) if is_dbus_timeout(&error) => ReadStep::Done(Err(PortalReadError::TimedOut)),
        Err(error) if is_portal_service_unavailable(&error) => {
            ReadStep::Done(Err(PortalReadError::Unavailable))
        }
        Err(_) => ReadStep::TryLegacyRead,
    }
}

pub(super) fn classify_legacy_read(
    result: Result<Option<glib::Variant>, glib::Error>,
) -> Result<ColorScheme, PortalReadError> {
    match result {
        Ok(reply) => decode_color_scheme(reply),
        Err(error) if is_dbus_timeout(&error) => Err(PortalReadError::TimedOut),
        Err(_) => Err(PortalReadError::Unavailable),
    }
}

#[cfg(not(test))]
fn connect_portal(inner: &Rc<RefCell<Inner>>, startup: StartupMode) {
    match startup {
        StartupMode::WaitForInitial => connect_portal_sync(inner),
        StartupMode::AsyncOnly => spawn_portal_connect(Rc::downgrade(inner)),
    }
}

#[cfg(not(test))]
fn connect_portal_sync(inner: &Rc<RefCell<Inner>>) {
    let Ok(connection) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        inner.borrow_mut().portal = PortalAvailability::Unavailable;
        return;
    };
    // Subscribe before the initial read so a change between the two is never missed.
    let subscription = subscribe_setting_changed(&connection, Rc::downgrade(inner));
    inner.borrow_mut().portal_subscription = Some(subscription);
    match read_portal_color_scheme_sync(&connection, PORTAL_STARTUP_BUDGET) {
        Ok(scheme) => {
            let mut state = inner.borrow_mut();
            state.portal = PortalAvailability::Available;
            state.portal_scheme = Some(scheme);
        }
        Err(PortalReadError::Unavailable) => {
            // Keep `portal_subscription` alive so Strata recovers live if the portal starts later.
            inner.borrow_mut().portal = PortalAvailability::Unavailable;
        }
        Err(PortalReadError::TimedOut) => {
            spawn_portal_probe(connection, Rc::downgrade(inner));
        }
    }
}

#[cfg(not(test))]
fn spawn_portal_connect(weak: Weak<RefCell<Inner>>) {
    glib::MainContext::default().spawn_local(async move {
        let Ok(connection) = gio::bus_get_future(gio::BusType::Session).await else {
            if let Some(inner) = weak.upgrade() {
                apply_async_probe_result(&inner, None);
            }
            return;
        };
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let subscription = subscribe_setting_changed(&connection, weak.clone());
        inner.borrow_mut().portal_subscription = Some(subscription);
        drop(inner);
        probe_portal_async(&connection, weak).await;
    });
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
        probe_portal_async(&connection, weak).await;
    });
}

#[cfg(not(test))]
async fn probe_portal_async(connection: &gio::DBusConnection, weak: Weak<RefCell<Inner>>) {
    let scheme = read_portal_color_scheme_async(connection, PORTAL_PROBE_TIMEOUT_MSEC)
        .await
        .ok();
    if let Some(inner) = weak.upgrade() {
        apply_async_probe_result(&inner, scheme);
    }
}

#[cfg(not(test))]
fn remaining_timeout_msec(deadline: Instant) -> Option<i32> {
    let millis = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    (millis > 0).then(|| i32::try_from(millis).unwrap_or(i32::MAX))
}

#[cfg(not(test))]
fn settings_call_message(method: &str) -> gio::DBusMessage {
    let message = gio::DBusMessage::new_method_call(
        Some(PORTAL_BUS),
        PORTAL_PATH,
        Some(PORTAL_SETTINGS_IFACE),
        method,
    );
    let body = (PORTAL_APPEARANCE_NAMESPACE, PORTAL_COLOR_SCHEME_KEY).to_variant();
    message.set_body(&body);
    message
}

// Avoid `gio::DBusMessage::to_gerror()`: gio-0.22 has an inverted `debug_assert_eq!`
// against `g_dbus_message_to_gerror()`'s return value, panicking on replies in debug builds.
pub(super) fn decode_reply_message(
    result: Result<gio::DBusMessage, glib::Error>,
) -> Result<Option<glib::Variant>, glib::Error> {
    let reply = result?;
    if reply.message_type() == gio::DBusMessageType::Error {
        let name = reply.error_name();
        let detail = reply.arg0();
        return Err(gio::DBusError::new_for_dbus_error(
            name.as_deref()
                .unwrap_or("org.freedesktop.DBus.Error.Failed"),
            detail.as_deref().unwrap_or(""),
        ));
    }
    Ok(reply.body())
}

#[cfg(not(test))]
fn read_portal_color_scheme_sync(
    connection: &gio::DBusConnection,
    budget: Duration,
) -> Result<ColorScheme, PortalReadError> {
    let deadline = Instant::now() + budget;
    let first_timeout = remaining_timeout_msec(deadline).ok_or(PortalReadError::TimedOut)?;
    match classify_read_one(send_settings_sync(connection, "ReadOne", first_timeout)) {
        ReadStep::Done(result) => result,
        ReadStep::TryLegacyRead => {
            let legacy_timeout =
                remaining_timeout_msec(deadline).ok_or(PortalReadError::TimedOut)?;
            classify_legacy_read(send_settings_sync(connection, "Read", legacy_timeout))
        }
    }
}

#[cfg(not(test))]
async fn read_portal_color_scheme_async(
    connection: &gio::DBusConnection,
    timeout_msec: i32,
) -> Result<ColorScheme, PortalReadError> {
    let first = send_settings_async(connection, "ReadOne", timeout_msec).await;
    match classify_read_one(first) {
        ReadStep::Done(result) => result,
        ReadStep::TryLegacyRead => {
            classify_legacy_read(send_settings_async(connection, "Read", timeout_msec).await)
        }
    }
}

#[cfg(not(test))]
fn send_settings_sync(
    connection: &gio::DBusConnection,
    method: &str,
    timeout_msec: i32,
) -> Result<Option<glib::Variant>, glib::Error> {
    let message = settings_call_message(method);
    let reply = connection
        .send_message_with_reply_sync(
            &message,
            gio::DBusSendMessageFlags::NONE,
            timeout_msec,
            gio::Cancellable::NONE,
        )
        .map(|(reply, _)| reply);
    decode_reply_message(reply)
}

#[cfg(not(test))]
async fn send_settings_async(
    connection: &gio::DBusConnection,
    method: &str,
    timeout_msec: i32,
) -> Result<Option<glib::Variant>, glib::Error> {
    let message = settings_call_message(method);
    decode_reply_message(
        connection
            .send_message_with_reply_future(&message, gio::DBusSendMessageFlags::NONE, timeout_msec)
            .await,
    )
}

fn is_dbus_timeout(error: &glib::Error) -> bool {
    error.matches(gio::IOErrorEnum::TimedOut)
        || matches!(
            gio::DBusError::remote_error(error).as_deref(),
            Some("org.freedesktop.DBus.Error.Timeout" | "org.freedesktop.DBus.Error.NoReply")
        )
}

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

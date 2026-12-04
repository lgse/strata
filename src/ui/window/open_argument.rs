// SPDX-License-Identifier: MIT

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{gio, glib, prelude::*};

use crate::{
    adapters::{gio_file_for_location, location_for_file, reveal_target_for_file},
    model::Location,
    services::sanitize_failure_message,
};

use super::{BrowserView, WeakBrowserView, present_target};

pub(super) const CONNECTING_DELAY: Duration = Duration::from_secs(1);

pub fn present_open(application: &gtk::Application, file: gio::File) {
    let Some(location) = location_for_file(&file) else {
        let location_text = sanitize_failure_message(&file.uri());
        tracing::warn!(
            location = %location_text,
            "target location could not be resolved"
        );
        let browser = present_target(application, None, Vec::new(), false, false, false);
        show_error_overlay(&browser, &location_text, None);
        return;
    };
    present_window(application, location, file);
}

pub(super) fn present_location_window(
    application: &gtk::Application,
    location: Location,
) -> BrowserView {
    let file = gio_file_for_location(&location);
    present_window(application, location, file)
}

fn present_window(
    application: &gtk::Application,
    location: Location,
    file: gio::File,
) -> BrowserView {
    let browser = present_target(
        application,
        Some(location.clone()),
        Vec::new(),
        false,
        false,
        false,
    );
    classify(browser.clone(), file, location);
    browser
}

pub(super) fn route_location(browser: BrowserView, location: Location) {
    classify(browser, gio_file_for_location(&location), location);
}

enum Kind {
    Directory,
    File,
}

struct OpenRequest {
    operation: gtk::MountOperation,
    timer: RefCell<Option<glib::SourceId>>,
    active: Cell<bool>,
}

impl OpenRequest {
    fn new(operation: gtk::MountOperation) -> Rc<Self> {
        Rc::new(Self {
            operation,
            timer: RefCell::new(None),
            active: Cell::new(true),
        })
    }

    fn finish(&self) {
        self.active.set(false);
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        self.operation.set_parent(None::<&gtk::Window>);
    }

    fn abort(&self) {
        if self.active.replace(false) {
            self.operation.reply(gio::MountOperationResult::Aborted);
        }
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        self.operation.set_parent(None::<&gtk::Window>);
    }
}

fn classify(browser: BrowserView, file: gio::File, location: Location) -> Rc<OpenRequest> {
    let generation = browser.browser().bump_navigation_generation();
    let parent = browser.overlay().root().and_downcast::<gtk::Window>();
    let request = OpenRequest::new(gtk::MountOperation::new(parent.as_ref()));
    let cleanup_request = request.clone();
    browser.set_navigation_cleanup(move || cleanup_request.abort());

    let connecting = browser.downgrade();
    let connecting_request = request.clone();
    let timer = glib::timeout_add_local_once(CONNECTING_DELAY, move || {
        connecting_request.timer.take();
        if connecting_request.active.get() {
            show_connecting(connecting, generation, connecting_request);
        }
    });
    request.timer.replace(Some(timer));

    let weak = browser.downgrade();
    let retry_file = file.clone();
    let retry_location = location.clone();
    let query_request = request.clone();
    glib::MainContext::default().spawn_local(async move {
        let outcome = query_kind(&file, Some(&query_request.operation)).await;
        let Some(browser) = weak.upgrade() else {
            query_request.abort();
            return;
        };
        if browser.browser().navigation_generation() != generation {
            query_request.abort();
            return;
        }
        query_request.finish();
        browser.finish_navigation_cleanup();
        clear_status(&browser);
        match outcome {
            Ok(Kind::Directory) => browser.navigate_location(location),
            Ok(Kind::File) => reveal_in_parent(&browser, &file, location),
            Err(error) => {
                tracing::warn!(
                    location = %location.diagnostic_path(),
                    error = %sanitize_failure_message(&error.to_string()),
                    "target location unavailable"
                );
                show_error(&browser, retry_file, retry_location);
            }
        }
    });
    request
}

/// A no-follow fallback preserves broken native symlinks as revealable entries.
async fn query_kind(
    file: &gio::File,
    operation: Option<&gtk::MountOperation>,
) -> Result<Kind, glib::Error> {
    let mut mounted = false;
    loop {
        match file
            .query_info_future(
                "standard::type",
                gio::FileQueryInfoFlags::NONE,
                glib::Priority::DEFAULT,
            )
            .await
        {
            Ok(info) => {
                return Ok(match info.file_type() {
                    gio::FileType::Directory | gio::FileType::Mountable => Kind::Directory,
                    _ => Kind::File,
                });
            }
            Err(error)
                if !mounted
                    && operation.is_some()
                    && error.matches(gio::IOErrorEnum::NotMounted) =>
            {
                mounted = true;
                if let Err(error) = file
                    .mount_enclosing_volume_future(gio::MountMountFlags::NONE, operation)
                    .await
                    && !error.matches(gio::IOErrorEnum::AlreadyMounted)
                {
                    return Err(error);
                }
            }
            Err(error) => {
                return match file
                    .query_info_future(
                        "standard::is-symlink",
                        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                        glib::Priority::DEFAULT,
                    )
                    .await
                {
                    Ok(info) if info.is_symlink() => Ok(Kind::File),
                    _ => Err(error),
                };
            }
        }
    }
}

fn reveal_in_parent(browser: &BrowserView, file: &gio::File, location: Location) {
    match reveal_target_for_file(file) {
        Some((parent, target)) => browser.reveal_locations(parent, vec![target], false),
        None => browser.navigate_location(location),
    }
}

pub(super) fn status_widget(overlay: &gtk::Overlay) -> Option<gtk::Widget> {
    let mut child = overlay.first_child();
    while let Some(widget) = child {
        if widget.has_css_class("open-argument-status") {
            return Some(widget);
        }
        child = widget.next_sibling();
    }
    None
}

pub(super) fn clear_status(browser: &BrowserView) {
    let overlay = browser.overlay();
    if let Some(widget) = status_widget(&overlay) {
        overlay.remove_overlay(&widget);
    }
}

pub(super) fn status_card() -> (gtk::Box, gtk::Box) {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("open-argument-status");
    row.add_css_class("open-argument-connecting");
    row.set_halign(gtk::Align::Center);
    row.set_valign(gtk::Align::Start);
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.append(&content);
    (row, content)
}

pub(super) fn show_connecting_overlay(
    browser: &BrowserView,
    message: &str,
    on_cancel: impl Fn() + 'static,
) {
    clear_status(browser);
    let overlay = browser.overlay();
    let (row, content) = status_card();

    let spinner = gtk::Spinner::new();
    spinner.start();
    content.append(&spinner);

    let label = gtk::Label::new(Some(message));
    label.add_css_class("form-message");
    // Wrap rather than push Cancel past the edge of a narrow pane, but only between words.
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::Word);
    label.set_max_width_chars(40);
    content.append(&label);

    let cancel = gtk::Button::with_label(&crate::i18n::tr("Cancel"));
    cancel.set_valign(gtk::Align::Center);
    content.append(&cancel);
    cancel.connect_clicked(move |_| on_cancel());

    overlay.add_overlay(&row);
}

/// Cancellation disowns late results because a native query may remain blocked in the kernel.
fn show_connecting(weak: WeakBrowserView, generation: u64, request: Rc<OpenRequest>) {
    let Some(browser) = weak.upgrade() else {
        return;
    };
    if browser.browser().navigation_generation() != generation {
        return;
    }
    let cancel_browser = browser.downgrade();
    show_connecting_overlay(
        &browser,
        &crate::i18n::tr("Connecting to location…"),
        move || {
            request.abort();
            if let Some(browser) = cancel_browser.upgrade() {
                browser.browser().bump_navigation_generation();
                browser.finish_navigation_cleanup();
                clear_status(&browser);
                browser.navigate_location(Location::local(super::home_directory()));
            }
        },
    );
}

fn show_error(browser: &BrowserView, file: gio::File, location: Location) {
    show_error_overlay(browser, &location.display_path(), Some((file, location)));
}

fn show_error_overlay(
    browser: &BrowserView,
    display_location: &str,
    retry_target: Option<(gio::File, Location)>,
) {
    let overlay = browser.overlay();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.add_css_class("open-argument-status");
    content.add_css_class("directory-feedback");
    content.set_halign(gtk::Align::Center);
    content.set_valign(gtk::Align::Center);

    let label = gtk::Label::new(Some(&rust_i18n::t!(
        "The requested location is unavailable\n%{value1}",
        value1 = display_location
    )));
    label.add_css_class("status-message");
    label.add_css_class("error");
    label.set_justify(gtk::Justification::Center);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    label.set_lines(3);
    label.set_max_width_chars(60);
    content.append(&label);

    if let Some((file, location)) = retry_target {
        let retry = gtk::Button::with_label(&crate::i18n::tr("Retry"));
        retry.add_css_class("retry-button");
        retry.set_halign(gtk::Align::Center);
        content.append(&retry);
        let retry_browser = browser.downgrade();
        retry.connect_clicked(move |_| {
            if let Some(browser) = retry_browser.upgrade() {
                clear_status(&browser);
                classify(browser, file.clone(), location.clone());
            }
        });
    }

    overlay.add_overlay(&content);
}

#[cfg(test)]
mod tests;

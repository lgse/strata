// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use rune::Tx;
use strata_core::{
    i18n::tr,
    model::{ArchiveFormat, FileEntry, Location},
};
use strata_fs::{
    adapters::{location_for_file, probes},
    services::LocationValidationError,
};

use super::{
    source::{ChooserFileSource, OUTSIDE_ROOT, is_remote_folder},
    state::{DestinationHost, PendingValidation, ValidateDestination},
};
use crate::{
    App,
    archive::{Afterwards, ExtractJob},
    clipboard::paths,
    commands::{Call, On, Outcome},
    error_dialog::{self, Error},
    menus,
    portal::{ChooserKind, ChooserRequest, Completion, PortalError, SelectedResult},
    removable, shell,
    slots::{Later, WeakLater},
    transfer::{SendToTransferContext, send_to_display_name},
};

pub(crate) type RemovableRootResolver = Rc<dyn Fn(&str) -> Option<PathBuf>>;
type ValidatedRoot = Rc<RefCell<Option<PathBuf>>>;
type Picked = Box<dyn FnOnce(&mut App, &mut Tx, Option<PathBuf>)>;

fn local_path(location: &Location) -> Option<PathBuf> {
    location.native_path().map(Path::to_path_buf)
}

/// A floating chooser for the host to open.
pub(crate) struct FloatingRequest {
    pub(crate) request: ChooserRequest,
    /// The folder it opens on, which the request can only name when it is local.
    pub(crate) initial: Location,
    pub(crate) source: Rc<ChooserFileSource>,
    pub(crate) destination: DestinationHost,
    pub(crate) completion: Completion,
}

/// What the asking window keeps of its floating chooser.
#[derive(Default)]
pub(crate) struct Floating {
    pending: Option<FloatingRequest>,
    open: bool,
    raise: bool,
}

/// Process-unique window key so simultaneous choosers in separate windows never collide.
fn next_token() -> String {
    static TOKENS: AtomicU64 = AtomicU64::new(1);
    format!("floating-{}", TOKENS.fetch_add(1, Ordering::Relaxed))
}

/// What the folder chosen is for.
enum Destined {
    Transfer {
        sources: Vec<Location>,
        move_sources: bool,
    },
    Extract(Box<FileEntry>, Afterwards),
    SendTo {
        device_id: String,
        opened_root: PathBuf,
        validated_root: ValidatedRoot,
        sources: Vec<Location>,
    },
    Pick(Picked),
}

impl Destined {
    fn finish(self, app: &mut App, chosen: Option<Location>, tx: &mut Tx) {
        let folder = chosen.as_ref().and_then(local_path);
        match (self, folder) {
            (Self::Pick(on_done), folder) => on_done(app, tx, folder),
            (
                Self::Transfer {
                    sources,
                    move_sources,
                },
                _,
            ) => {
                if let Some(folder) = chosen {
                    crate::transfer::transfer_to_chosen(app, folder, sources, move_sources);
                }
            }
            (Self::Extract(entry, afterwards), Some(folder)) => {
                let job = ExtractJob::new(*entry, Location::local(folder), afterwards);
                crate::archive::extract_to_chosen(app, job, tx)
            }
            (
                Self::SendTo {
                    device_id,
                    opened_root,
                    validated_root,
                    sources,
                },
                Some(folder),
            ) => finish_send_to_folder(
                app,
                folder,
                sources,
                &device_id,
                &opened_root,
                &validated_root,
            ),
            (Self::Extract(..) | Self::SendTo { .. }, None) => {}
        }
    }
}

fn finish_send_to_folder(
    app: &mut App,
    folder: PathBuf,
    sources: Vec<Location>,
    device_id: &str,
    opened_root: &Path,
    validated_root: &ValidatedRoot,
) {
    let Some(current_root) = validated_root.take() else {
        error_dialog::show(
            app,
            Error::new(tr("Destination unavailable"), unavailable()),
        );
        return;
    };
    if let Ok(relative) = folder.strip_prefix(&current_root) {
        shell::saved(app).change(|preferences| {
            preferences.remember_send_to_destination(device_id, relative, None);
        });
    }
    crate::transfer::send_to(
        app,
        Location::local(folder),
        sources,
        SendToTransferContext {
            device_name: send_to_display_name(device_id, opened_root),
        },
    );
}

/// The floating chooser the window asked for, once.
pub(crate) fn take(app: &mut App) -> Option<FloatingRequest> {
    app.chooser.floating.pending.take()
}

pub(crate) fn take_raise(app: &mut App) -> bool {
    std::mem::take(&mut app.chooser.floating.raise)
}

/// Whether a floating chooser is open over the window: it has the keyboard then.
#[cfg(feature = "qa")]
pub(crate) fn is_open(app: &App) -> bool {
    app.chooser.floating.open
}

/// Whether the window asked for a floating chooser that no host has taken yet.
#[cfg(feature = "qa")]
pub(crate) fn has_pending(app: &App) -> bool {
    app.chooser.floating.pending.is_some()
}

/// "Copy to…" on the entry menu.
pub(crate) fn copy_to(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    transfer_to(app, call, false)
}

/// "Move to…" on the entry menu.
pub(crate) fn move_to(app: &mut App, call: &Call<'_>, _: &mut Tx) -> Outcome {
    transfer_to(app, call, true)
}

/// The "Extract to folder" rows on an archive's entry menu.
pub(crate) fn extract_to(app: &mut App, call: &Call<'_>, afterwards: Afterwards) -> Outcome {
    let On::Row((depth, id)) = call.on else {
        return Outcome::Declined;
    };
    if crate::remote_status::out_of_reach(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    let archive = menus::context_entries(app, depth, id)
        .map(|(entry, _)| entry)
        .filter(|entry| ArchiveFormat::for_entry(entry).is_some());
    let Some(entry) = archive.filter(|entry| entry.location.native_path().is_some()) else {
        return Outcome::Ran;
    };
    if crate::remote_status::out_of_reach(app, None, std::slice::from_ref(&entry)) {
        return Outcome::Ran;
    }
    let base = entry
        .location
        .parent()
        .and_then(|parent| parent.native_path().map(Path::to_path_buf))
        .map_or_else(home, Location::local);
    let accept = match afterwards {
        Afterwards::Keep => tr("Extract here"),
        Afterwards::Remove => tr("Extract here and delete"),
    };
    let labels = (tr("Extract to"), accept);
    let destined = Destined::Extract(Box::new(entry), afterwards);
    open(app, labels, base, destined);
    Outcome::Ran
}

fn transfer_to(app: &mut App, call: &Call<'_>, move_sources: bool) -> Outcome {
    let On::Row((depth, id)) = call.on else {
        return Outcome::Declined;
    };
    if crate::remote_status::out_of_reach(app, Some(depth), &[]) {
        return Outcome::Ran;
    }
    let entries = menus::context_entries(app, depth, id)
        .map(|(_, entries)| entries)
        .unwrap_or_default();
    if crate::remote_status::out_of_reach(app, None, &entries) {
        return Outcome::Ran;
    }
    let sources: Vec<Location> = entries.into_iter().map(|entry| entry.location).collect();
    choose_transfer(app, sources, move_sources);
    Outcome::Ran
}

pub(crate) fn choose_transfer(app: &mut App, sources: Vec<Location>, move_sources: bool) {
    if !transferable(&sources, move_sources)
        || (move_sources && crate::write_access::refuse_changing(app, &sources))
    {
        return;
    }
    let base = active_transfer_folder(app);
    let labels = if move_sources {
        (tr("Move to"), tr("Move here"))
    } else {
        (tr("Copy to"), tr("Copy here"))
    };
    let destined = Destined::Transfer {
        sources,
        move_sources,
    };
    open(app, labels, base, destined);
}

/// Opens an in-process folder chooser over the window and delivers the chosen folder,
/// or `None` when cancelled.
pub(crate) fn pick_folder(
    app: &mut App,
    title: String,
    accept_label: String,
    on_done: impl FnOnce(&mut App, &mut Tx, Option<PathBuf>) + 'static,
) {
    let base = active_local_folder(app);
    open(
        app,
        (title, accept_label),
        base,
        Destined::Pick(Box::new(on_done)),
    );
}

pub(crate) fn pick_file(
    app: &mut App,
    title: String,
    accept_label: String,
    on_done: impl FnOnce(&mut App, &mut Tx, Option<PathBuf>) + 'static,
) {
    let base = active_local_folder(app);
    open_spec(
        app,
        OpenSpec {
            title,
            accept_label,
            base,
            root_limit: None,
            allow_create: false,
            directory: false,
            validate: Rc::new(existing_file),
            destined: Destined::Pick(Box::new(on_done)),
        },
    );
}

fn home() -> Location {
    Location::local(crate::launch::home_directory())
}

fn active_local_folder(app: &App) -> Location {
    app.browser
        .active_location()
        .filter(|location| location.native_path().is_some())
        .unwrap_or_else(home)
}

fn active_transfer_folder(app: &App) -> Location {
    app.browser
        .active_location()
        .filter(|location| {
            location.native_path().is_some()
                || (is_remote_folder(location)
                    && !crate::remote_status::is_location_disconnected(app, location))
        })
        .unwrap_or_else(home)
}

/// Something to transfer, and, for a move, nothing GVfs cannot remove from where it is.
fn transferable(sources: &[Location], move_sources: bool) -> bool {
    !sources.is_empty() && (!move_sources || sources.iter().all(paths::can_remove))
}

/// "Choose folder…" inside `Send to…` for a removable device.
pub(crate) fn send_to(app: &mut App, device_id: String, sources: Vec<Location>) {
    send_to_with_resolver(
        app,
        device_id,
        sources,
        Rc::new(removable::removable_destination_root),
    );
}

pub(crate) fn send_to_with_resolver(
    app: &mut App,
    device_id: String,
    sources: Vec<Location>,
    resolve: RemovableRootResolver,
) {
    if sources.is_empty() {
        return;
    }
    let root = resolve(&device_id);
    let later = app.chooser.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let root = match root {
            Some(root) => probes::writable_folder(&root).await.ok().flatten(),
            None => None,
        };
        later.then(move |app: &mut App, _: &mut Tx| {
            let Some(root) = root else {
                error_dialog::show(
                    app,
                    Error::new(tr("Destination unavailable"), unavailable()),
                );
                return true;
            };
            open_send_to_chooser(app, device_id, root, sources, resolve);
            true
        });
        crate::host::queues::wake_pending();
    });
}

fn open_send_to_chooser(
    app: &mut App,
    device_id: String,
    root: PathBuf,
    sources: Vec<Location>,
    resolve: RemovableRootResolver,
) {
    let validated_root: ValidatedRoot = Rc::new(RefCell::new(None));
    let validate = send_to_validator(device_id.clone(), root.clone(), resolve, &validated_root);
    open_spec(
        app,
        OpenSpec {
            title: tr("Send to folder"),
            accept_label: tr("Copy here"),
            base: Location::local(&root),
            root_limit: Some(root.clone()),
            allow_create: false,
            directory: true,
            validate,
            destined: Destined::SendTo {
                device_id,
                opened_root: root,
                validated_root,
                sources,
            },
        },
    );
}

fn send_to_validator(
    device_id: String,
    opened_root: PathBuf,
    resolve: RemovableRootResolver,
    validated_root: &ValidatedRoot,
) -> ValidateDestination {
    let validated = Rc::clone(validated_root);
    Rc::new(move |chosen: &Location| -> PendingValidation {
        let root = resolve(&device_id);
        let relative = chosen
            .native_path()
            .and_then(|path| path.strip_prefix(&opened_root).ok())
            .map(Path::to_path_buf);
        Box::pin(validate_send_to_folder(
            root,
            relative,
            Rc::clone(&validated),
        ))
    })
}

fn unavailable() -> String {
    tr("The removable device is no longer available.")
}

/// Accepts only an existing folder inside the device's current root, and records that root.
async fn validate_send_to_folder(
    root: Option<PathBuf>,
    relative: Option<PathBuf>,
    validated: ValidatedRoot,
) -> Result<Location, String> {
    let root = root.ok_or_else(unavailable)?;
    let current_root = probes::writable_folder(&root)
        .await
        .ok()
        .flatten()
        .ok_or_else(unavailable)?;
    let outside = || tr(OUTSIDE_ROOT);
    let relative = relative.ok_or_else(outside)?;
    let destination = probes::destination_folder(&current_root.join(relative))
        .await
        .ok()
        .filter(|destination| destination.starts_with(&current_root))
        .ok_or_else(outside)?;
    validated.replace(Some(current_root));
    Ok(Location::local(destination))
}

struct OpenSpec {
    title: String,
    accept_label: String,
    base: Location,
    root_limit: Option<PathBuf>,
    allow_create: bool,
    directory: bool,
    validate: ValidateDestination,
    destined: Destined,
}

fn open(
    app: &mut App,
    (title, accept_label): (String, String),
    base: Location,
    destined: Destined,
) {
    open_spec(
        app,
        OpenSpec {
            title,
            accept_label,
            base,
            root_limit: None,
            allow_create: true,
            directory: true,
            validate: Rc::new(existing_folder),
            destined,
        },
    );
}

fn open_spec(app: &mut App, spec: OpenSpec) {
    let parent_size_hint = app.window_size();
    let floating = &mut app.chooser.floating;
    if floating.open {
        floating.raise = true;
        return;
    }
    floating.open = true;
    let confined = spec.root_limit.is_some();
    let source = match spec.destined {
        Destined::Transfer { .. } => ChooserFileSource::with_remote(),
        _ => ChooserFileSource::new(spec.root_limit),
    };
    let request = ChooserRequest {
        token: next_token(),
        title: spec.title,
        accept_label: spec.accept_label,
        modal: true,
        parent: None,
        parent_size_hint,
        initial_directory: local_path(&spec.base).unwrap_or_else(crate::launch::home_directory),
        kind: ChooserKind::Open {
            directory: spec.directory,
            multiple: false,
        },
        filters: Vec::new(),
        current_filter: None,
        choices: Vec::new(),
    };
    let completion = answered(app.chooser.later.clone(), spec.destined);
    floating.pending = Some(FloatingRequest {
        request,
        initial: spec.base,
        source,
        destination: DestinationHost {
            allow_create: spec.allow_create,
            confined,
            validate: spec.validate,
        },
        completion,
    });
}

/// Resets `floating.open` if a chooser completion is dropped without being invoked.
struct ResetOpen(Option<WeakLater<App>>);

impl ResetOpen {
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for ResetOpen {
    fn drop(&mut self) {
        if let Some(later) = self.0.take().and_then(|weak| weak.upgrade()) {
            later.then(|app: &mut App, _: &mut Tx| {
                app.chooser.floating.open = false;
                app.chooser.floating.raise = false;
                true
            });
            crate::host::queues::wake_pending();
        }
    }
}

/// The chooser's answer, applied by the asking window.
fn answered(later: Later<App>, destined: Destined) -> Completion {
    let mut guard = ResetOpen(Some(later.downgrade()));
    Box::new(move |result| {
        guard.disarm();
        let chosen = chosen_location(result);
        later.then(move |app: &mut App, tx: &mut Tx| {
            app.chooser.floating.open = false;
            app.chooser.floating.raise = false;
            destined.finish(app, chosen, tx);
            true
        });
    })
}

fn chosen_location(result: Result<SelectedResult, PortalError>) -> Option<Location> {
    let uri = result.ok()?.uris.into_iter().next()?;
    location_for_file(&gio::File::for_uri(&uri))
}

fn existing_folder(folder: &Location) -> PendingValidation {
    let folder = folder.clone();
    Box::pin(async move {
        let checked = match folder.native_path() {
            Some(path) => probes::destination_folder(path).await.map(|_| None),
            None => probes::remote_destination_folder(&folder).await,
        };
        match checked {
            Ok(Some(false)) => Err(crate::write_access::explanation(&folder)),
            Ok(_) => Ok(folder),
            Err(LocationValidationError::Missing | LocationValidationError::NotDirectory) => {
                Err(tr("Choose an existing folder."))
            }
            Err(error) => Err(error.message()),
        }
    })
}

fn existing_file(file: &Location) -> PendingValidation {
    let file = file.clone();
    Box::pin(async move {
        let path = local_path(&file);
        let is_file = gio::spawn_blocking(move || path.is_some_and(|path| path.is_file()))
            .await
            .unwrap_or(false);
        if is_file {
            Ok(file)
        } else {
            Err(tr("This path is not a file."))
        }
    })
}

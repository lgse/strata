// SPDX-License-Identifier: MIT

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[cfg(any(test, feature = "rar"))]
use std::process::Command;

use crate::services::{ModelPreviewStage, model_preview::MAX_MODEL_INPUT_BYTES};

#[cfg(feature = "rar")]
pub mod archive;
pub mod archive_listing;
pub mod browser;
pub mod executable_metadata;
mod flatpak;
pub mod media;
pub mod metadata;
mod model;
pub mod plugin_process;
pub mod raw_metadata;
pub mod runtime;

mod command;
mod operation;
mod output;
mod process;

pub use browser::clear_preview_cache;
#[cfg(test)]
use command::polaris_gpu_available_at;
#[cfg(any(test, feature = "rar"))]
use command::sandbox_input_path;
use command::{SandboxCommand, runtime_command};
pub use command::{gpu_devices, numbered_name, polaris_gpu_available, sandbox_tool};
pub use operation::{
    CoverFormat, DocumentFormat, ImageRenderEdge, MediaPreviewBackend, PDF_PASSWORD_PROTECTED,
    ParseOperation, PdfPreviewError, PdfRenderSize,
};
#[cfg(test)]
use output::{OutputError, first_memory_backed, memory_directory, prune_orphaned_private_outputs};
use output::{
    PrivateOutput, archive_output_error, read_metadata, read_private_output, valid_output,
};
pub use output::{keep_outputs_in_memory, png_dimensions, staging_directory};
pub(crate) use process::{Renderer, child_pidfd, wait_step};
use process::{
    kill_renderer, monitor_renderer, spawn_in_flatpak, spawn_renderer, terminate,
    wait_for_renderer, wait_for_renderer_reporting,
};

const WALL_TIME_LIMIT: Duration = Duration::from_secs(12);
const ADDRESS_SPACE_LIMIT_BYTES: u64 = 2 * 1024 * 1024 * 1024;
pub const FILE_SIZE_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
const TEMPORARY_STORAGE_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_RASTER_INPUT_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_ARCHIVE_COVER_INPUT_BYTES: u64 = 128 * 1024 * 1024;
pub const MAX_OUTPUT_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_TEXT_LAYER_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl From<Arc<AtomicBool>> for Cancellation {
    fn from(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }
}

impl Cancellation {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub struct ParseOutput {
    pub data: Vec<u8>,
    pub page: i32,
    pub pages: i32,
    pub source_size: Option<(u32, u32)>,
    pub text_layer: Option<crate::services::PdfTextLayer>,
    pub model_mesh: Option<crate::services::ModelMesh>,
}

/// One sandboxed parse: the input, what to produce from it, and how to stop.
pub struct ParseRequest<'a> {
    pub input: &'a Path,
    pub operation: ParseOperation,
    pub value: i32,
    pub media_backend: MediaPreviewBackend,
    pub cancellation: &'a Cancellation,
}

pub fn parse(
    input: &Path,
    operation: ParseOperation,
    value: i32,
    media_backend: MediaPreviewBackend,
    cancellation: &Cancellation,
) -> Result<ParseOutput, String> {
    let request = ParseRequest {
        input,
        operation,
        value,
        media_backend,
        cancellation,
    };
    parse_with_progress(request, &|_| {})
}

/// Extracts plain text for all pages of a PDF in one sandboxed pass.
pub fn extract_pdf_text(
    input: &Path,
    cancellation: &Cancellation,
) -> Result<crate::services::PdfTextIndex, String> {
    let output = parse(
        input,
        ParseOperation::PreviewPdfText,
        0,
        MediaPreviewBackend::Software,
        cancellation,
    )?;
    crate::services::PdfTextIndex::from_json(&output.data)
}

pub fn parse_with_progress(
    request: ParseRequest<'_>,
    progress: &dyn Fn(ModelPreviewStage),
) -> Result<ParseOutput, String> {
    let archive = matches!(request.operation, ParseOperation::ArchiveList { .. });
    let cancellation = request.cancellation;
    match parse_sandboxed(request, progress) {
        Err(error) if archive && hides_archive_failure(cancellation, &error) => {
            Err(archive_listing::ARCHIVE_PREVIEW_FAILED_MESSAGE.to_owned())
        }
        result => result,
    }
}

/// Archive failures other than the documented contract messages are reported generically.
fn hides_archive_failure(cancellation: &Cancellation, message: &str) -> bool {
    !cancellation.is_cancelled() && !is_archive_contract_message(message)
}

fn is_archive_contract_message(message: &str) -> bool {
    message == archive_listing::INVALID_ARCHIVE
        || message == archive_listing::ARCHIVE_TOO_LARGE_MESSAGE
        || message == "Preview cancelled"
        || message == crate::services::file_activity::HELD_FOR_OPERATION
}

fn parse_sandboxed(
    request: ParseRequest<'_>,
    progress: &dyn Fn(ModelPreviewStage),
) -> Result<ParseOutput, String> {
    if request.cancellation.is_cancelled() {
        return Err("Preview cancelled".to_owned());
    }
    if request.operation.is_media() {
        return Err("Media previews require a decoded-frame session".into());
    }
    let canonical = request
        .input
        .canonicalize()
        .map_err(|error| crate::error_text::io_error_message(&error))?;
    let stop = request.cancellation.clone();
    let hold = Arc::new(crate::services::file_activity::hold(
        [request.input, &canonical],
        move || stop.cancel(),
    )?);
    let request = ParseRequest {
        input: &canonical,
        ..request
    };
    hold.settle(parse_canonical(request, progress, Arc::clone(&hold)))
}

fn input_limit_message(operation: &ParseOperation) -> String {
    match operation {
        ParseOperation::InspectImage | ParseOperation::ConvertImage => {
            "The image exceeds the 32 MiB conversion limit. Choose a smaller image.".to_owned()
        }
        ParseOperation::PreviewRoute(_) => {
            "This route file exceeds the 32 MiB preview limit.".to_owned()
        }
        ParseOperation::PreviewModel(_) => {
            const _: () = assert!(
                MAX_MODEL_INPUT_BYTES == 128 * 1024 * 1024,
                "update the model size limit message and its catalog entry"
            );
            "This model file exceeds the 128 MiB preview limit. Try a smaller or lower-detail version.".to_owned()
        }
        _ => "Preview input exceeds the supported size limit".to_owned(),
    }
}

fn check_input(input: &Path, operation: &ParseOperation) -> Result<(), String> {
    let input_metadata =
        fs::metadata(input).map_err(|error| crate::error_text::io_error_message(&error))?;
    if !input_metadata.is_file() {
        return Err("Preview input is not a regular file".to_owned());
    }
    if operation
        .input_size_limit()
        .is_some_and(|limit| input_metadata.len() > limit)
    {
        return Err(input_limit_message(operation));
    }
    Ok(())
}

fn archive_secret(operation: &ParseOperation) -> Result<Option<rustix::fd::OwnedFd>, String> {
    let ParseOperation::ArchiveList {
        password: Some(password),
        ..
    } = operation
    else {
        return Ok(None);
    };
    stage_secret_anon(password.expose().as_bytes()).map(Some)
}

fn spawn_sandboxed(request: &ParseRequest<'_>, output: &PrivateOutput) -> Result<Renderer, String> {
    let secret = archive_secret(&request.operation)?;
    let run = SandboxCommand {
        input: request.input,
        output: output.path(),
        operation: request.operation.clone(),
        value: request.value,
        media_backend: request.media_backend,
        devices: &[],
        trailing: secret.iter().map(|_| "0".to_owned()).collect(),
    };
    if crate::flatpak::is_sandboxed() {
        return run
            .flatpak()
            .and_then(|flatpak| {
                spawn_in_flatpak(flatpak::Request {
                    stdin: secret,
                    ..flatpak
                })
            })
            .map_err(|error| sandbox_start_failed(&error));
    }
    let current_executable = std::env::current_exe()
        .map_err(|error| format!("Unable to locate the Strata executable: {error}"))?;
    let running_executable = PathBuf::from(format!("/proc/{}/exe", std::process::id()));
    let executable =
        resolve_renderer_executable(&current_executable, &running_executable, output.path())?;
    let bwrap = crate::trusted_command::resolve_unprivileged("bwrap")
        .map_err(|error| sandbox_unavailable(&error))?;
    let mut command = run.bubblewrap(&bwrap, &executable);
    if let Some(secret) = secret {
        // Command duplicates only this child's stdin; concurrent spawns cannot inherit the secret.
        command.stdin(Stdio::from(fs::File::from(secret)));
    }
    command.stderr(Stdio::null());
    command.stdout(Stdio::null());
    let child = spawn_renderer(&mut command).map_err(|error| sandbox_start_failed(&error))?;
    drop(command);
    Ok(child)
}

fn renderer_timeout(operation: &ParseOperation) -> Duration {
    match operation {
        ParseOperation::DocumentImage
        | ParseOperation::DocumentEmbeddedImage(_)
        | ParseOperation::DocumentMermaid
        | ParseOperation::DocumentMath { .. } => Duration::from_secs(3),
        _ => WALL_TIME_LIMIT,
    }
}

fn is_model_thumbnail(operation: &ParseOperation) -> bool {
    matches!(operation, ParseOperation::PreviewModel(render)
        if render.purpose == crate::services::ModelRenderPurpose::Thumbnail)
}

/// Forwards each new, plausible model stage the helper reports while it runs.
struct ModelProgress<'a> {
    enabled: bool,
    output: &'a Path,
    previous: Option<ModelPreviewStage>,
    progress: &'a dyn Fn(ModelPreviewStage),
}

impl ModelProgress<'_> {
    fn reported_stage(&self) -> Option<ModelPreviewStage> {
        let bytes = read_private_output(&self.output.join("result.progress"), 128).ok()?;
        let stage = serde_json::from_slice::<ModelPreviewStage>(&bytes).ok()?;
        let implausible = matches!(stage, ModelPreviewStage::Rendering { triangles }
            if triangles > crate::services::model_preview::MAX_MODEL_TRIANGLES);
        (!implausible).then_some(stage)
    }

    fn poll(&mut self) {
        if !self.enabled {
            return;
        }
        let Some(stage) = self.reported_stage() else {
            return;
        };
        if self.previous != Some(stage) {
            self.previous = Some(stage);
            (self.progress)(stage);
        }
    }
}

fn reports_failure(operation: &ParseOperation) -> bool {
    matches!(
        operation,
        ParseOperation::PreviewModel(_)
            | ParseOperation::PreviewRoute(_)
            | ParseOperation::InspectImage
            | ParseOperation::ConvertImage
            | ParseOperation::PreviewPdf(_)
            | ParseOperation::PreviewPdfText
    )
}

fn reported_failure(operation: &ParseOperation, data: Vec<u8>) -> Option<String> {
    if !matches!(
        operation,
        ParseOperation::PreviewPdf(_) | ParseOperation::PreviewPdfText
    ) {
        return String::from_utf8(data).ok();
    }
    matches!(
        serde_json::from_slice::<PdfPreviewError>(&data),
        Ok(PdfPreviewError::PasswordProtected)
    )
    .then(|| PDF_PASSWORD_PROTECTED.to_owned())
}

fn renderer_failure(operation: &ParseOperation, output: &Path) -> String {
    if !reports_failure(operation) {
        return "The sandboxed preview renderer failed".to_owned();
    }
    read_private_output(&output.join("result.error"), 512)
        .ok()
        .and_then(|data| reported_failure(operation, data))
        .unwrap_or_else(|| "The sandboxed preview renderer failed".to_owned())
}

fn output_limit(operation: &ParseOperation) -> u64 {
    match operation {
        ParseOperation::InspectImage => 32,
        ParseOperation::MediaMetadata
        | ParseOperation::AudioTags
        | ParseOperation::RawMetadata
        | ParseOperation::ExecutableMetadata => metadata::MAX_METADATA_BYTES,
        _ => MAX_OUTPUT_BYTES,
    }
}

fn read_output_data(operation: &ParseOperation, output: &Path) -> Result<Vec<u8>, String> {
    let is_archive = matches!(operation, ParseOperation::ArchiveList { .. });
    let result_path = output.join(operation.output_name());
    let data = read_private_output(&result_path, output_limit(operation)).map_err(|error| {
        if is_archive {
            archive_output_error(&error)
        } else {
            error.message()
        }
    })?;
    if !valid_output(operation.clone(), &data) {
        return Err(if is_archive {
            archive_listing::INVALID_ARCHIVE.to_owned()
        } else {
            "The preview renderer produced invalid image data".to_owned()
        });
    }
    Ok(data)
}

fn read_text_layer(
    operation: &ParseOperation,
    output: &Path,
) -> Option<crate::services::PdfTextLayer> {
    if !matches!(operation, ParseOperation::PreviewPdf(_)) {
        return None;
    }
    read_private_output(&output.join("result.text"), MAX_TEXT_LAYER_BYTES)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

fn read_source_size(operation: &ParseOperation, output: &Path) -> Option<(u32, u32)> {
    if !matches!(
        operation,
        ParseOperation::PreviewImage
            | ParseOperation::PreviewImageAt(_)
            | ParseOperation::PreviewRaw
            | ParseOperation::DocumentImage
            | ParseOperation::DocumentEmbeddedImage(_)
    ) {
        return None;
    }
    let (width, height) = read_metadata(&output.join("result.meta"));
    let width = u32::try_from(width).ok()?;
    let height = u32::try_from(height).ok()?;
    ((1..=1_000_000).contains(&width) && (1..=1_000_000).contains(&height))
        .then_some((width, height))
}

fn read_parse_output(operation: ParseOperation, output: &Path) -> Result<ParseOutput, String> {
    let data = read_output_data(&operation, output)?;
    let (page, pages) = if matches!(operation, ParseOperation::PreviewPdf(_)) {
        read_metadata(&output.join("result.meta"))
    } else {
        (0, 0)
    };
    let source_size = read_source_size(&operation, output);
    let model_mesh = if let ParseOperation::PreviewModel(render) = operation {
        model::read_mesh(render, &output.join("result.model"))?
    } else {
        None
    };
    // A page without an extractable text layer (scanned images, malformed layout)
    // still previews; selection just stays unavailable there.
    let text_layer = read_text_layer(&operation, output);
    Ok(ParseOutput {
        data,
        page,
        pages,
        source_size,
        text_layer,
        model_mesh,
    })
}

fn browser_output(rendered: browser::PreviewRender) -> ParseOutput {
    ParseOutput {
        data: rendered.png,
        page: 0,
        pages: 0,
        source_size: rendered.source_size,
        text_layer: None,
        model_mesh: None,
    }
}

fn parse_canonical(
    request: ParseRequest<'_>,
    progress: &dyn Fn(ModelPreviewStage),
    hold: Arc<crate::services::file_activity::Hold>,
) -> Result<ParseOutput, String> {
    let ParseRequest {
        input,
        ref operation,
        cancellation,
        ..
    } = request;
    check_input(input, operation)?;
    if let Some(result) = browser::preview(input, operation, cancellation) {
        return result.map(browser_output);
    }
    let output = Arc::new(
        PrivateOutput::create_for(input)
            .map_err(|error| crate::error_text::io_error_message(&error))?,
    );
    let mut child = spawn_sandboxed(&request, &output)?;
    let timeout = renderer_timeout(operation);
    let mut model_progress = ModelProgress {
        enabled: matches!(operation, ParseOperation::PreviewModel(_)),
        output: output.path(),
        previous: None,
        progress,
    };
    let mut poll_progress = || model_progress.poll();
    let namespace_reported = child.namespace_reported();
    let status = if is_model_thumbnail(operation) {
        model::wait_for_thumbnail(
            child,
            cancellation,
            timeout,
            &mut poll_progress,
            Arc::clone(&output),
            hold,
        )?
    } else {
        wait_for_renderer_reporting(&mut child, cancellation, timeout, &mut poll_progress)?
    };
    if !status.success() {
        if let Some(error) = runtime_configuration_error(true) {
            return Err(error);
        }
        if !namespace_reported {
            return Err(sandbox_could_not_start());
        }
        return Err(renderer_failure(operation, output.path()));
    }
    read_parse_output(request.operation, output.path())
}

// A memfd avoids named-file residue and dependence on TMPDIR's O_TMPFILE support.
// CLOEXEC prevents unrelated children from inheriting it before the renderer spawns.
pub fn stage_secret_anon(secret: &[u8]) -> Result<rustix::fd::OwnedFd, String> {
    use rustix::fs::{MemfdFlags, Mode, fchmod, memfd_create};
    use std::io::{Seek, Write};

    let fd = memfd_create(c"strata-preview-password", MemfdFlags::CLOEXEC)
        .map_err(|error| format!("Unable to stage the preview secret: {error}"))?;
    fchmod(&fd, Mode::from_bits_truncate(0o600))
        .map_err(|error| format!("Unable to stage the preview secret: {error}"))?;
    let mut file = std::fs::File::from(fd);
    file.write_all(secret)
        .map_err(|error| format!("Unable to stage the preview secret: {error}"))?;
    file.seek(std::io::SeekFrom::Start(0))
        .map_err(|error| format!("Unable to stage the preview secret: {error}"))?;
    Ok(file.into())
}

fn resolve_renderer_executable(
    current: &Path,
    running: &Path,
    private_output: &Path,
) -> Result<PathBuf, String> {
    if current.is_file() {
        return Ok(current.to_path_buf());
    }

    let snapshot = private_output.join("strata-preview-helper");
    fs::copy(running, &snapshot)
        .map_err(|error| format!("Unable to preserve the running Strata executable: {error}"))?;
    Ok(snapshot)
}

const DIAGNOSTICS_POINTER: &str =
    "%{reason} Open Settings → Diagnostics to check the preview sandbox.";

fn with_diagnostics_pointer(reason: String) -> String {
    rust_i18n::t!(DIAGNOSTICS_POINTER, reason = reason).into_owned()
}

/// Matches the pointer as a suffix, so every translation must lead with `%{reason}`.
pub fn points_to_diagnostics(message: &str) -> bool {
    message.ends_with(with_diagnostics_pointer(String::new()).trim())
}

/// Fixed text for a missing or untrusted bubblewrap; the detail names system directories.
pub fn sandbox_unavailable(detail: &str) -> String {
    tracing::warn!(detail, "the bubblewrap sandbox is unavailable");
    with_diagnostics_pointer(crate::i18n::tr(
        "Bubblewrap (bwrap) isn't installed, so no thumbnails or previews can be shown.",
    ))
}

pub(crate) fn sandbox_could_not_start() -> String {
    with_diagnostics_pointer(crate::i18n::tr(
        "The sandbox couldn't start. Unprivileged user namespaces may be disabled or restricted, for example by AppArmor.",
    ))
}

pub(crate) fn sandbox_worker_exited() -> String {
    with_diagnostics_pointer(crate::i18n::tr(
        "The sandbox worker exited before it was ready.",
    ))
}

pub(crate) fn runtime_configuration_error(needs_prlimit: bool) -> Option<String> {
    let message = match runtime::configuration_problem(runtime::current(), needs_prlimit)? {
        runtime::ConfigurationProblem::PrlimitMissing { path } => rust_i18n::t!(
            "prlimit wasn't found at %{path}, so no thumbnails or previews can be shown.",
            path = path
        )
        .into_owned(),
        runtime::ConfigurationProblem::RootMissing { path } => rust_i18n::t!(
            "The preview sandbox runtime path wasn't found at %{path}. Check STRATA_SANDBOX_ROOT.",
            path = path
        )
        .into_owned(),
    };
    Some(with_diagnostics_pointer(message))
}

pub fn sandbox_start_failed(error: &io::Error) -> String {
    tracing::warn!(%error, "unable to start the sandbox");
    rust_i18n::t!(
        "Unable to start the sandbox: %{error}",
        error = crate::error_text::io_error_detail(error)
    )
    .into_owned()
}

#[cfg(test)]
mod tests;

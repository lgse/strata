// SPDX-License-Identifier: MIT

#[cfg(test)]
mod tests;

use std::{
    io::Read,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use super::private_volumes;

pub const CANONICAL_MAX_EDGE: i32 = 256;
/// Canonical PNG files are tens of kilobytes; anything past this is hostile or corrupt and is a miss without being read.
const MAX_DISK_THUMBNAIL_BYTES: u64 = 2 * 1024 * 1024;
/// Foreign spec-following `large` entries peak at 256 px too; anything wider is rejected before allocation.
const MAX_CACHED_DIMENSION: u32 = 512;
const MAX_CACHED_PIXELS: u64 = 512 * 512;
/// Only guards the normalization decode against absurd inputs.
const MAX_RENDER_BYTES: usize = 32 * 1024 * 1024;
/// Sandboxed thumbnail/preview renders stay well below these bounds; prevents main-process OOM on crafted headers.
const MAX_RENDER_DIMENSION: u32 = 4096;
const MAX_RENDER_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_RENDER_DECODE_ALLOC: u64 = 64 * 1024 * 1024;
const RAW_RENDER_KEYWORD: &str = "X-Strata-Raw-Render";
const RAW_RENDER_REVISION: &str = "1";

pub fn lookup(path: &Path, mtime: i64) -> Option<Vec<u8>> {
    let (uri, name) = cache_key(path)?;
    let bucket = Bucket::of(path, false)?;
    let bytes = read_bounded(&bucket.dir.join(name))?;
    let (width, height) = png_dimensions(&bytes)?;
    if width == 0 || height == 0 || width > MAX_CACHED_DIMENSION || height > MAX_CACHED_DIMENSION {
        return None;
    }
    if u64::from(width) * u64::from(height) > MAX_CACHED_PIXELS {
        return None;
    }
    let tags = read_thumb_tags(&bytes)?;
    if tags.uri != uri || tags.mtime != mtime.to_string() {
        return None;
    }
    if crate::sandbox::raw_metadata::is_raw(path)
        && tags.raw_render.as_deref() != Some(RAW_RENDER_REVISION)
    {
        return None;
    }
    Some(bytes)
}

/// Best effort: failures are silently dropped. Only rendered bytes reach here, so nothing writes negative-cache files.
pub fn store(path: &Path, mtime: i64, png: &[u8]) {
    if png.is_empty() || png.len() > MAX_RENDER_BYTES {
        return;
    }
    let Some((uri, name)) = cache_key(path) else {
        return;
    };
    let Some(bucket) = Bucket::of(path, true) else {
        return;
    };
    if ensure_cache_dir(&bucket.dir).is_err() {
        return;
    }
    let raw = crate::sandbox::raw_metadata::is_raw(path);
    let Ok(tagged) = normalize_to_canonical(png, &uri, mtime, raw) else {
        return;
    };
    let _ignored = crate::storage::atomic_write(&bucket.dir.join(name), &tagged);
}

/// Folders below `thumbnails`: `large/` and, for failures, `fail/<program>/`.
const SHARED_CACHE_DEPTH: usize = 2;

/// Deletes from the shared cache the thumbnails, whichever program made them, of files on
/// the volumes that keep their own. Returns how many it deleted.
pub fn remove_private_volume_thumbnails() -> usize {
    let Some(tree) = shared_cache_dir().and_then(|bucket| Some(bucket.parent()?.to_path_buf()))
    else {
        return 0;
    };
    let mut removed = 0;
    if !private_volumes::roots().is_empty() {
        sweep_shared_cache(&tree, SHARED_CACHE_DEPTH, &mut removed);
    }
    removed
}

fn sweep_shared_cache(directory: &Path, depth: usize, removed: &mut usize) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_file() {
            *removed += usize::from(remove_if_private(&path));
        } else if kind.is_dir() && depth > 0 {
            sweep_shared_cache(&path, depth - 1, removed);
        }
    }
}

fn remove_if_private(thumbnail: &Path) -> bool {
    thumbnail_source(thumbnail)
        .is_some_and(|source| private_volumes::resolved_root_for(&source).is_some())
        && std::fs::remove_file(thumbnail).is_ok()
}

fn thumbnail_source(thumbnail: &Path) -> Option<PathBuf> {
    let tags = read_thumb_tags(&read_bounded(thumbnail)?)?;
    glib::filename_from_uri(&tags.uri)
        .ok()
        .map(|(path, _)| path)
}

struct Bucket {
    dir: PathBuf,
    _volume: Option<private_volumes::Store>,
}

impl Bucket {
    /// The shared cache, or the file's own volume when that is encrypted apart from the home
    /// directory. `None` there means the thumbnail stays in memory: the shared cache is on the
    /// system disk, so it is never the fallback.
    fn of(path: &Path, create: bool) -> Option<Self> {
        let volume = match private_volumes::resolved_root_for(path) {
            Some(root) => Some(private_volumes::Store::open(&root, create)?),
            None => None,
        };
        let dir = match &volume {
            Some(volume) => volume.path().join("thumbnails").join("large"),
            None => shared_cache_dir()?,
        };
        (!is_inside_thumbnail_tree(path, &dir)).then_some(Self {
            dir,
            _volume: volume,
        })
    }
}

/// The digest is only a file name, where MD5's weakness is irrelevant; GLib keeps keys matching other spec-following applications.
fn cache_key(path: &Path) -> Option<(String, String)> {
    let uri = gtk_glib_filename_to_uri(path)?;
    Some((
        uri.clone(),
        format!("{}.png", glib_md5_hex(uri.as_bytes())?),
    ))
}

fn glib_md5_hex(data: &[u8]) -> Option<String> {
    let mut checksum = glib::Checksum::new(glib::ChecksumType::Md5)?;
    checksum.update(data);
    checksum.string()
}

fn gtk_glib_filename_to_uri(path: &Path) -> Option<String> {
    glib::filename_to_uri(path, None)
        .ok()
        .map(|uri| uri.to_string())
}

#[cfg(any(test, feature = "test-support"))]
static CACHE_DIR_OVERRIDE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Test-only bucket override: mutating process-global environment in tests is unsafe and racy, so tests swap this cell instead.
#[cfg(test)]
fn set_cache_dir_override(dir: Option<PathBuf>) {
    match CACHE_DIR_OVERRIDE.lock() {
        Ok(mut slot) => *slot = dir,
        Err(poison) => {
            CACHE_DIR_OVERRIDE.clear_poison();
            *poison.into_inner() = dir;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
fn cache_dir_override() -> Option<PathBuf> {
    match CACHE_DIR_OVERRIDE.lock() {
        Ok(slot) => slot.clone(),
        Err(poison) => {
            CACHE_DIR_OVERRIDE.clear_poison();
            poison.into_inner().clone()
        }
    }
}

fn shared_cache_dir() -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(dir) = cache_dir_override() {
        return Some(dir);
    }
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".cache"))
        })?;
    Some(base.join("thumbnails").join("large"))
}

/// Thumbnailing the cache's own entries adds a file per file and never converges, so the whole `thumbnails` tree is excluded; lexical and resolved paths both count so symlinks cannot slip through.
fn is_inside_thumbnail_tree(path: &Path, bucket: &Path) -> bool {
    let Some(root) = bucket.parent() else {
        return false;
    };
    let resolved_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let resolved_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    [path, resolved_path.as_path()]
        .iter()
        .any(|candidate| candidate.starts_with(root) || candidate.starts_with(&resolved_root))
}

/// 0700 so other users cannot plant symlinks or FIFOs in the bucket; repairs the mode when the directory already exists.
fn ensure_cache_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Symlinks, FIFOs, oversized, and sparse entries are misses that never allocate past the bound.
fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    // `NONBLOCK`: opening a FIFO without it would wait for a writer forever.
    let fd = rustix::fs::open(
        path,
        rustix::fs::OFlags::RDONLY
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::CLOEXEC
            | rustix::fs::OFlags::NONBLOCK,
        rustix::fs::Mode::empty(),
    )
    .ok()?;
    let stat = rustix::fs::fstat(&fd).ok()?;
    if rustix::fs::FileType::from_raw_mode(stat.st_mode) != rustix::fs::FileType::RegularFile {
        return None;
    }
    let file = std::fs::File::from(fd);
    let mut bytes = Vec::new();
    file.take(MAX_DISK_THUMBNAIL_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_DISK_THUMBNAIL_BYTES {
        return None;
    }
    Some(bytes)
}

struct CanonicalMeta<'a> {
    uri: &'a str,
    mtime: i64,
    raw: bool,
}

/// Pure-Rust bounded PNG decode: never sniffs non-PNG formats or invokes `gdk-pixbuf` in the main process.
fn decode_render_png(png: &[u8]) -> Result<image::DynamicImage, String> {
    let (width, height) =
        png_dimensions(png).ok_or_else(|| "thumbnail is not a valid PNG".to_owned())?;
    if width == 0
        || height == 0
        || width > MAX_RENDER_DIMENSION
        || height > MAX_RENDER_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_RENDER_PIXELS
    {
        return Err("thumbnail dimensions exceed normalization bounds".to_owned());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_RENDER_DIMENSION);
    limits.max_image_height = Some(MAX_RENDER_DIMENSION);
    limits.max_alloc = Some(MAX_RENDER_DECODE_ALLOC);
    let mut reader =
        image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

fn encode_canonical_png(
    image: &image::DynamicImage,
    has_alpha: bool,
    meta: CanonicalMeta<'_>,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, image.width(), image.height());
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder
            .add_text_chunk("Thumb::URI".to_owned(), meta.uri.to_owned())
            .map_err(|error| error.to_string())?;
        encoder
            .add_text_chunk("Thumb::MTime".to_owned(), meta.mtime.to_string())
            .map_err(|error| error.to_string())?;
        if meta.raw {
            encoder
                .add_text_chunk(
                    RAW_RENDER_KEYWORD.to_owned(),
                    RAW_RENDER_REVISION.to_owned(),
                )
                .map_err(|error| error.to_string())?;
        }
        let (color, raw_pixels) = if has_alpha {
            (png::ColorType::Rgba, image.to_rgba8().into_raw())
        } else {
            (png::ColorType::Rgb, image.to_rgb8().into_raw())
        };
        encoder.set_color(color);
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&raw_pixels)
            .map_err(|error| error.to_string())?;
    }
    Ok(bytes)
}

/// The output always has a maximum edge of 256 px, so a tiny view can never poison the shared bucket.
fn normalize_to_canonical(png: &[u8], uri: &str, mtime: i64, raw: bool) -> Result<Vec<u8>, String> {
    let decoded = decode_render_png(png)?;
    let (width, height) = (decoded.width(), decoded.height());
    if width == 0 || height == 0 {
        return Err("thumbnail decoded to empty dimensions".to_owned());
    }
    let has_alpha = decoded.color().has_alpha();
    let canonical_edge = CANONICAL_MAX_EDGE as u32;
    let long_edge = width.max(height);
    let image = if long_edge == canonical_edge {
        decoded
    } else {
        let scale = f64::from(canonical_edge) / f64::from(long_edge);
        let scaled_width = ((f64::from(width) * scale).round() as u32).max(1);
        let scaled_height = ((f64::from(height) * scale).round() as u32).max(1);
        decoded.resize_exact(
            scaled_width,
            scaled_height,
            image::imageops::FilterType::Triangle,
        )
    };
    encode_canonical_png(&image, has_alpha, CanonicalMeta { uri, mtime, raw })
}

fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if png.get(..SIGNATURE.len())? != SIGNATURE {
        return None;
    }
    let mut position = SIGNATURE.len();
    let length = u32::from_be_bytes(png.get(position..position + 4)?.try_into().ok()?) as usize;
    let kind = png.get(position + 4..position + 8)?;
    if kind != b"IHDR" || length < 13 {
        return None;
    }
    let data = png.get(position + 8..position + 8 + 13)?;
    let width = u32::from_be_bytes(data[0..4].try_into().ok()?);
    let height = u32::from_be_bytes(data[4..8].try_into().ok()?);
    position = position
        .checked_add(8)?
        .checked_add(length)?
        .checked_add(4)?;
    if position > png.len() {
        return None;
    }
    Some((width, height))
}

#[derive(Debug, PartialEq)]
struct ThumbTags {
    uri: String,
    mtime: String,
    raw_render: Option<String>,
}

/// Never panics on hostile input: the shared cache is world-writable data.
fn read_thumb_tags(png: &[u8]) -> Option<ThumbTags> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if png.get(..SIGNATURE.len())? != SIGNATURE {
        return None;
    }
    let mut uri = None;
    let mut mtime = None;
    let mut raw_render = None;
    let mut position = SIGNATURE.len();
    while position.checked_add(8)? <= png.len() {
        let length = u32::from_be_bytes(png.get(position..position + 4)?.try_into().ok()?) as usize;
        let kind = png.get(position + 4..position + 8)?;
        let data_end = position.checked_add(8)?.checked_add(length)?;
        if data_end.checked_add(4)? > png.len() {
            return None;
        }
        if kind == b"tEXt" {
            let data = &png[position + 8..data_end];
            if let Some(nul) = data.iter().position(|byte| *byte == 0) {
                let (keyword, value) = (&data[..nul], &data[nul + 1..]);
                if keyword == b"Thumb::URI" {
                    uri = std::str::from_utf8(value).ok().map(str::to_owned);
                } else if keyword == b"Thumb::MTime" {
                    mtime = std::str::from_utf8(value).ok().map(str::to_owned);
                } else if keyword == RAW_RENDER_KEYWORD.as_bytes() {
                    raw_render = std::str::from_utf8(value).ok().map(str::to_owned);
                }
            }
        }
        if kind == b"IEND" {
            break;
        }
        position = data_end + 4;
    }
    Some(ThumbTags {
        uri: uri?,
        mtime: mtime?,
        raw_render,
    })
}

// SPDX-License-Identifier: MIT

//! Mounted encrypted volumes kept apart from the home directory: dm-crypt volumes that neither
//! the home directory nor the root filesystem is on, and encrypting overlays such as gocryptfs
//! or eCryptfs that do not hold the home directory. What Strata derives from a file on one is
//! kept in a folder on that volume, so locking the volume locks it too. Nested volumes are each
//! their own: a file belongs to the innermost one.

#[cfg(test)]
mod tests;

use std::{
    collections::BTreeSet,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use rustix::fs::{FileType, Mode, OFlags};

use super::{MountTable, mount_watch};

const SYSFS_BLOCK_DEVICES: &str = "/sys/dev/block";
/// Deeper than any real stack of partitions, RAID, LVM and dm-crypt.
const MAX_STACK_DEPTH: usize = 8;

type Device = (u32, u32);
type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Volume {
    root: PathBuf,
    /// `st_dev` of the mounted filesystem, to tell it from whatever its mount point holds later.
    device: u64,
}

struct State {
    enabled: bool,
    mounted: Vec<Volume>,
    #[cfg(any(test, feature = "test-support"))]
    declared: Vec<Volume>,
    subscribers: Vec<(u64, Callback)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    // On until the preferences say otherwise, so nothing is written before they are read.
    enabled: true,
    mounted: Vec::new(),
    #[cfg(any(test, feature = "test-support"))]
    declared: Vec::new(),
    subscribers: Vec::new(),
});
static NEXT_SUBSCRIBER: AtomicU64 = AtomicU64::new(1);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

impl State {
    fn volumes(&self) -> Vec<Volume> {
        if !self.enabled {
            return Vec::new();
        }
        #[cfg_attr(
            not(any(test, feature = "test-support")),
            expect(unused_mut, reason = "only tests declare volumes")
        )]
        let mut volumes = self.mounted.clone();
        #[cfg(any(test, feature = "test-support"))]
        volumes.extend(self.declared.iter().cloned());
        volumes
    }
}

fn change(apply: impl FnOnce(&mut State)) {
    let callbacks: Vec<Callback> = {
        let mut state = state();
        let before = state.volumes();
        apply(&mut state);
        if state.volumes() == before {
            return;
        }
        state
            .subscribers
            .iter()
            .map(|(_, callback)| Arc::clone(callback))
            .collect()
    };
    for callback in callbacks {
        callback();
    }
}

/// While off, no volume counts and nothing is read from one.
pub fn set_enabled(enabled: bool) {
    change(|state| state.enabled = enabled);
}

pub struct Subscription {
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        state().subscribers.retain(|(id, _)| *id != self.id);
    }
}

/// `callback` runs after [`roots`] changed, on the thread that changed it.
pub fn subscribe(callback: impl Fn() + Send + Sync + 'static) -> Subscription {
    let id = NEXT_SUBSCRIBER.fetch_add(1, Ordering::Relaxed);
    state().subscribers.push((id, Arc::new(callback)));
    Subscription { id }
}

pub fn roots() -> Vec<PathBuf> {
    state()
        .volumes()
        .into_iter()
        .map(|volume| volume.root)
        .collect()
}

/// The volume `path` is on, by its name alone: a link in an ordinary folder is not followed.
pub fn root_for(path: &Path) -> Option<PathBuf> {
    volume_for(path).map(|volume| volume.root)
}

/// Like [`root_for`], and follows links. Touches the filesystem when such a volume is mounted.
pub fn resolved_root_for(path: &Path) -> Option<PathBuf> {
    if state().volumes().is_empty() {
        return None;
    }
    root_for(path).or_else(|| root_for(&std::fs::canonicalize(path).ok()?))
}

fn volume_for(path: &Path) -> Option<Volume> {
    let volume = state()
        .volumes()
        .into_iter()
        .filter(|volume| path.starts_with(&volume.root))
        .max_by_key(|volume| volume.root.as_os_str().len())?;
    let nested = mount_watch::latest()
        .mount_point_for(path)
        .is_some_and(|point| point != volume.root && point.starts_with(&volume.root));
    (!nested).then_some(volume)
}

/// Resolved once, at start-up: the mount table is matched by name while a home directory may be
/// a link onto another volume, and the watcher's thread must not wait on one that hangs.
fn home_directory() -> Option<&'static Path> {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = PathBuf::from(std::env::var_os("HOME").filter(|home| !home.is_empty())?);
        Some(std::fs::canonicalize(&home).unwrap_or(home))
    })
    .as_deref()
}

pub(super) fn refresh(table: &MountTable) {
    // Tests declare their volumes: the disks of the machine they run on must not decide what a
    // test writes, or where.
    if cfg!(any(test, feature = "test-support")) {
        return;
    }
    let Some(home) = home_directory() else {
        return;
    };
    let mounted: Vec<Volume> = detect(table, Path::new(SYSFS_BLOCK_DEVICES), home, &device_of_node)
        .into_iter()
        .filter_map(|root| {
            let device = std::fs::metadata(&root).ok()?.dev();
            Some(Volume { root, device })
        })
        .collect();
    change(|state| state.mounted = mounted);
}

/// Mount points, in order, of the protected volumes: encrypting overlays that neither are nor
/// hold the home directory, and the volumes of [`dm_crypt_volumes`].
fn detect(
    table: &MountTable,
    sysfs: &Path,
    home: &Path,
    device_of_node: &dyn Fn(&Path) -> Option<Device>,
) -> Vec<PathBuf> {
    let mut protected = dm_crypt_volumes(table, sysfs, home, device_of_node);
    protected.extend(
        table
            .encrypting_overlays()
            .into_iter()
            .filter(|point| !home.starts_with(point))
            .map(Path::to_path_buf),
    );
    // The mount table lists them in no fixed order, and a reordering is not a change to announce.
    protected.sort();
    protected.dedup();
    protected
}

/// Mount points of the volumes with a dm-crypt layer that neither the home directory's volume
/// nor the root filesystem's has. The root filesystem stays unlocked for the whole session and
/// has no folder a user can write, so its own mapping is not one to keep data on.
fn dm_crypt_volumes(
    table: &MountTable,
    sysfs: &Path,
    home: &Path,
    device_of_node: &dyn Fn(&Path) -> Option<Device>,
) -> Vec<PathBuf> {
    let layers = |device: Device, source: &Path| {
        let device = if device.0 == 0 {
            // Btrfs shows an anonymous device number: the source node has the real one.
            device_of_node(source)
        } else {
            Some(device)
        };
        device.map_or_else(BTreeSet::new, |device| encryption_layers(sysfs, device))
    };
    let candidates: Vec<(&Path, BTreeSet<String>)> = table
        .block_backed()
        .into_iter()
        .map(|(point, device, source)| (point, layers(device, source)))
        .filter(|(_, layers)| !layers.is_empty())
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let system_layers: BTreeSet<String> = [home, Path::new("/")]
        .into_iter()
        .filter_map(|path| table.block_backing(path))
        .flat_map(|(device, source)| layers(device, source))
        .collect();
    candidates
        .into_iter()
        .filter(|(_, layers)| !layers.is_subset(&system_layers))
        .map(|(point, _)| point.to_path_buf())
        .collect()
}

fn device_of_node(node: &Path) -> Option<Device> {
    let stat = rustix::fs::stat(node).ok()?;
    (FileType::from_raw_mode(stat.st_mode) == FileType::BlockDevice).then(|| {
        (
            rustix::fs::major(stat.st_rdev),
            rustix::fs::minor(stat.st_rdev),
        )
    })
}

/// The device-mapper UUIDs of the encrypting mappings `device` is, or is stacked on.
fn encryption_layers(sysfs: &Path, device: Device) -> BTreeSet<String> {
    let mut layers = BTreeSet::new();
    collect_layers(
        &sysfs.join(format!("{}:{}", device.0, device.1)),
        MAX_STACK_DEPTH,
        &mut layers,
    );
    layers
}

fn collect_layers(node: &Path, depth: usize, layers: &mut BTreeSet<String>) {
    if let Ok(uuid) = std::fs::read_to_string(node.join("dm/uuid")) {
        let uuid = uuid.trim();
        if encrypts(uuid) {
            layers.insert(uuid.to_owned());
        }
    }
    if depth == 0 {
        return;
    }
    let Ok(below) = std::fs::read_dir(node.join("slaves")) else {
        return;
    };
    for device in below.flatten() {
        collect_layers(&device.path(), depth - 1, layers);
    }
}

/// cryptsetup names every mapping `CRYPT-<kind>-…`; verity and integrity mappings hide nothing.
fn encrypts(dm_uuid: &str) -> bool {
    dm_uuid
        .strip_prefix("CRYPT-")
        .is_some_and(|kind| !kind.starts_with("VERITY") && !kind.starts_with("INTEGRITY"))
}

/// A volume's folder for this user, held open. Paths under [`Self::path`] stay inside that
/// folder even if the volume is unmounted and its mount point reused while the store is alive.
///
/// Holding one keeps the volume busy: drop it as soon as the files are read or written.
pub struct Store {
    directory: OwnedFd,
}

impl Store {
    /// `None` when `root` is not such a volume now, or its folder is missing and `create` is
    /// off, cannot be made (a read-only volume), or is not this user's own directory.
    pub fn open(root: &Path, create: bool) -> Option<Self> {
        let volume = state()
            .volumes()
            .into_iter()
            .find(|volume| volume.root == root)?;
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mount = rustix::fs::open(root, flags, Mode::empty()).ok()?;
        if rustix::fs::fstat(&mount).ok()?.st_dev != volume.device {
            return None;
        }
        let owner = rustix::process::geteuid();
        let name = format!(".strata-{}", owner.as_raw());
        let directory = match rustix::fs::openat(&mount, &name, flags, Mode::empty()) {
            Ok(directory) => directory,
            Err(rustix::io::Errno::NOENT) if create => {
                match rustix::fs::mkdirat(&mount, &name, Mode::RWXU) {
                    Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                    Err(_) => return None,
                }
                rustix::fs::openat(&mount, &name, flags, Mode::empty()).ok()?
            }
            Err(_) => return None,
        };
        let stat = rustix::fs::fstat(&directory).ok()?;
        if stat.st_uid != owner.as_raw() || stat.st_dev != volume.device {
            return None;
        }
        if stat.st_mode & 0o777 != 0o700 {
            rustix::fs::fchmod(&directory, Mode::RWXU).ok()?;
        }
        Some(Self { directory })
    }

    pub fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.directory.as_raw_fd()))
    }
}

#[cfg(any(test, feature = "test-support"))]
pub struct DeclaredVolume {
    root: PathBuf,
}

#[cfg(any(test, feature = "test-support"))]
impl Drop for DeclaredVolume {
    fn drop(&mut self) {
        change(|state| state.declared.retain(|volume| volume.root != self.root));
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn declare_for_test(root: &Path) -> DeclaredVolume {
    let volume = Volume {
        root: root.to_path_buf(),
        device: std::fs::metadata(root)
            .unwrap_or_else(|error| panic!("{} is a folder: {error}", root.display()))
            .dev(),
    };
    change(|state| state.declared.push(volume));
    DeclaredVolume {
        root: root.to_path_buf(),
    }
}

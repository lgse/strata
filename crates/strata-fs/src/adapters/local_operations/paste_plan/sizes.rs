// SPDX-License-Identifier: MIT

use super::*;

pub(in crate::adapters::local_operations) fn copy_failure_on_fat32(
    error: &glib::Error,
    fat32_destination: bool,
) -> (Option<String>, bool) {
    if was_cancelled(error) {
        return (None, false);
    }
    if !fat32_destination {
        return (Some(crate::services::gio_error_message(error)), false);
    }
    let description = if error.message().contains("File too large") {
        crate::i18n::tr(
            "A file is too large for this FAT32 drive (maximum file size: 4 GiB). Use an exFAT or another large-file-capable drive instead.",
        )
    } else {
        crate::services::gio_error_message(error)
    };
    let details = rust_i18n::t!(
        "Earlier completed copies may still be writing; wait for safe eject before unplugging. Details: %{error}",
        error = crate::services::gio_error_detail(error)
    );
    (
        Some(crate::i18n::join_sentences(&description, &details)),
        true,
    )
}

/// Size probes never fail with NoSpace on their own, so the code marks this refusal.
pub(in crate::adapters::local_operations) fn fat32_file_too_large(name: &str) -> glib::Error {
    glib::Error::new(
        gio::IOErrorEnum::NoSpace,
        &rust_i18n::t!(
            "%{name} is too large for a FAT32 drive (maximum file size: 4 GiB). Use an exFAT or another large-file-capable drive instead.",
            name = name
        ),
    )
}

#[derive(Clone)]
pub(in crate::adapters::local_operations) struct TransferEstimate {
    pub(in crate::adapters::local_operations) bytes: Option<u64>,
    pub(in crate::adapters::local_operations) files: usize,
    pub(in crate::adapters::local_operations) kind: gio::FileType,
    pub(in crate::adapters::local_operations) filesystem: Option<glib::GString>,
}

pub(in crate::adapters::local_operations) fn transfer_size(
    file: gio::File,
    cancellable: gio::Cancellable,
    max_file_size: Option<u64>,
) -> Pin<Box<dyn Future<Output = Result<TransferEstimate, glib::Error>>>> {
    Box::pin(async move {
        let info = await_cancellable(&file, &cancellable, |file, cancellable, result| {
            file.query_info_async(
                "standard::type,standard::size,id::filesystem",
                gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
                glib::Priority::DEFAULT,
                Some(cancellable),
                move |output| result.resolve(output),
            );
        })
        .await?;
        let filesystem = info.attribute_string(gio::FILE_ATTRIBUTE_ID_FILESYSTEM);
        if info.file_type() != gio::FileType::Directory {
            return file_estimate(&file, &info, max_file_size, filesystem);
        }
        folder_estimate(&file, (&cancellable, max_file_size), filesystem).await
    })
}

fn file_estimate(
    file: &gio::File,
    info: &gio::FileInfo,
    max_file_size: Option<u64>,
    filesystem: Option<glib::GString>,
) -> Result<TransferEstimate, glib::Error> {
    let size = info
        .has_attribute(gio::FILE_ATTRIBUTE_STANDARD_SIZE)
        .then(|| info.size().max(0) as u64);
    if info.file_type() == gio::FileType::Regular && exceeds(max_file_size, size) {
        return Err(fat32_file_too_large(
            &transfer_source_name(file)
                .unwrap_or_default()
                .to_string_lossy(),
        ));
    }
    Ok(TransferEstimate {
        bytes: size,
        files: 1,
        kind: info.file_type(),
        filesystem,
    })
}

fn exceeds(limit: Option<u64>, size: Option<u64>) -> bool {
    matches!((limit, size), (Some(limit), Some(size)) if size > limit)
}

async fn folder_estimate(
    file: &gio::File,
    (cancellable, max_file_size): (&gio::Cancellable, Option<u64>),
    filesystem: Option<glib::GString>,
) -> Result<TransferEstimate, glib::Error> {
    let enumerator = gio_close::enumerate_children(
        file,
        "standard::name",
        gio::FileQueryInfoFlags::NOFOLLOW_SYMLINKS,
        Some(cancellable),
    )
    .await?;
    let mut estimate = TransferEstimate {
        bytes: Some(0_u64),
        files: 0_usize,
        kind: gio::FileType::Directory,
        filesystem,
    };
    loop {
        let children = next_children(&enumerator, cancellable).await?;
        if children.is_empty() {
            return Ok(estimate);
        }
        for chunk in children.chunks(MAX_LOCAL_IO_WORKERS) {
            add_children(&mut estimate, file, chunk, (cancellable, max_file_size)).await?;
        }
    }
}

async fn add_children(
    estimate: &mut TransferEstimate,
    file: &gio::File,
    chunk: &[gio::FileInfo],
    (cancellable, max_file_size): (&gio::Cancellable, Option<u64>),
) -> Result<(), glib::Error> {
    let context = glib::MainContext::default();
    let tasks = chunk
        .iter()
        .map(|child| {
            context.spawn_local(transfer_size(
                file.child(child.name()),
                cancellable.clone(),
                max_file_size,
            ))
        })
        .collect::<Vec<_>>();
    for task in tasks {
        let child_size = task
            .await
            .map_err(|_| io_error("Transfer-size worker failed"))??;
        estimate.bytes = estimate
            .bytes
            .and_then(|total| child_size.bytes.and_then(|size| total.checked_add(size)));
        estimate.files = estimate.files.saturating_add(child_size.files);
    }
    Ok(())
}

/// What an item adds to the progress totals; `None` where that is unknown.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::adapters::local_operations) struct Contents {
    pub(in crate::adapters::local_operations) bytes: Option<u64>,
    pub(in crate::adapters::local_operations) files: Option<usize>,
}

impl Contents {
    const EMPTY: Self = Self {
        bytes: Some(0),
        files: Some(0),
    };

    fn of(estimate: Option<&TransferEstimate>) -> Self {
        Self {
            bytes: estimate.and_then(|estimate| estimate.bytes),
            files: estimate.map(|estimate| estimate.files),
        }
    }

    pub(in crate::adapters::local_operations) fn plus(self, more: Self) -> Self {
        Self {
            bytes: self
                .bytes
                .zip(more.bytes)
                .and_then(|(bytes, more)| bytes.checked_add(more)),
            files: self
                .files
                .zip(more.files)
                .map(|(files, more)| files.saturating_add(more)),
        }
    }
}

#[derive(Debug)]
pub(in crate::adapters::local_operations) struct TransferSizes {
    contents: RefCell<Vec<Contents>>,
    /// Folders whose contents were left unread, which count as empty until they are.
    unread: RefCell<HashSet<usize>>,
    pub(in crate::adapters::local_operations) total: Contents,
    pub(in crate::adapters::local_operations) kinds: Vec<Option<gio::FileType>>,
    /// Known only for items GIO read, whose names no mount's own rules decide.
    pub(in crate::adapters::local_operations) filesystems: Vec<Option<glib::GString>>,
}

impl TransferSizes {
    fn new(estimates: Vec<Option<TransferEstimate>>, reads_contents: &[bool]) -> Self {
        let contents = estimates
            .iter()
            .map(|estimate| Contents::of(estimate.as_ref()))
            .collect::<Vec<_>>();
        let kinds = estimates
            .iter()
            .map(|estimate| estimate.as_ref().map(|estimate| estimate.kind))
            .collect::<Vec<_>>();
        let unread = kinds
            .iter()
            .zip(reads_contents)
            .enumerate()
            .filter(|(_, (kind, reads))| **kind == Some(gio::FileType::Directory) && !**reads)
            .map(|(index, _)| index)
            .collect();
        Self {
            total: contents
                .iter()
                .copied()
                .fold(Contents::EMPTY, Contents::plus),
            contents: RefCell::new(contents),
            unread: RefCell::new(unread),
            kinds,
            filesystems: estimates
                .into_iter()
                .map(|estimate| estimate?.filesystem)
                .collect(),
        }
    }

    pub(in crate::adapters::local_operations) fn contents(&self, index: usize) -> Contents {
        self.contents.borrow()[index]
    }
}

/// A folder a move left unread because a rename takes it whole.
#[derive(Clone)]
pub(in crate::adapters::local_operations) struct UnreadFolder {
    sizes: Rc<TransferSizes>,
    index: usize,
    source: gio::File,
}

impl UnreadFolder {
    pub(in crate::adapters::local_operations) fn of(
        sizes: &Rc<TransferSizes>,
        index: usize,
        source: &gio::File,
    ) -> Option<Self> {
        sizes.unread.borrow().contains(&index).then(|| Self {
            sizes: sizes.clone(),
            index,
            source: source.clone(),
        })
    }

    /// Adds what a copy of the folder will transfer to the totals, once no rename could move it.
    /// After a cancel nothing is added, and the copy stops by itself.
    pub(in crate::adapters::local_operations) async fn count(
        &self,
        progress: Option<&TransferProgressTracker>,
        cancellable: &gio::Cancellable,
    ) {
        if !self.sizes.unread.borrow_mut().remove(&self.index) {
            return;
        }
        let Ok(read) = transfer_sizes(std::slice::from_ref(&self.source), cancellable, None).await
        else {
            return;
        };
        self.sizes.contents.borrow_mut()[self.index] = read.total;
        if let Some(progress) = progress {
            progress.expect_more(read.total);
        }
    }
}

/// Reads every item in full.
pub(in crate::adapters::local_operations) async fn transfer_sizes(
    files: &[gio::File],
    cancellable: &gio::Cancellable,
    max_file_size: Option<u64>,
) -> Result<TransferSizes, glib::Error> {
    transfer_sizes_reading(files, vec![true; files.len()], cancellable, max_file_size).await
}

/// Reads the contents of native folders only where `reads_contents` says so.
pub(in crate::adapters::local_operations) async fn transfer_sizes_reading(
    files: &[gio::File],
    mut reads_contents: Vec<bool>,
    cancellable: &gio::Cancellable,
    max_file_size: Option<u64>,
) -> Result<TransferSizes, glib::Error> {
    let mut native = Vec::new();
    let mut remote = Vec::new();
    for (index, file) in files.iter().enumerate() {
        match native_path(file) {
            Some(path) => native.push((
                index,
                walk::Item {
                    path,
                    reads_contents: reads_contents[index],
                },
            )),
            None => remote.push(index),
        }
    }
    let (indices, items): (Vec<_>, Vec<_>) = native.into_iter().unzip();
    let mut estimates = vec![None; files.len()];
    match walk::native_estimates(items, cancellable, max_file_size).await {
        Ok(sized) => {
            for (index, estimate) in indices.into_iter().zip(sized) {
                estimates[index] = estimate;
            }
        }
        Err(error) if ends_sizing(&error) => return Err(error),
        // The workers could not run, so GIO reads these items too.
        Err(_) => remote.extend(indices),
    }
    for index in &remote {
        reads_contents[*index] = true;
    }
    for (index, estimate) in gio_estimates(files, &remote, cancellable, max_file_size).await? {
        estimates[index] = estimate;
    }
    Ok(TransferSizes::new(estimates, &reads_contents))
}

fn ends_sizing(error: &glib::Error) -> bool {
    was_cancelled(error) || error.matches(gio::IOErrorEnum::NoSpace)
}

async fn gio_estimates(
    files: &[gio::File],
    indices: &[usize],
    cancellable: &gio::Cancellable,
    max_file_size: Option<u64>,
) -> Result<Vec<(usize, Option<TransferEstimate>)>, glib::Error> {
    let context = glib::MainContext::default();
    let mut estimates = Vec::with_capacity(indices.len());
    for chunk in indices.chunks(MAX_LOCAL_IO_WORKERS) {
        let tasks = chunk
            .iter()
            .map(|index| {
                let size = transfer_size(files[*index].clone(), cancellable.clone(), max_file_size);
                (*index, context.spawn_local(size))
            })
            .collect();
        for (index, sized) in join_local_tasks(tasks).await {
            match sized {
                Ok(Err(error)) if ends_sizing(&error) => return Err(error),
                sized => estimates.push((index, sized.ok().and_then(Result::ok))),
            }
        }
    }
    Ok(estimates)
}

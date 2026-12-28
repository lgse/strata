// SPDX-License-Identifier: MIT

pub(crate) mod actions;
mod dropped_content;
#[cfg(test)]
mod file_activity_tests;
pub mod file_providers;
mod file_source;
mod item_identity;
pub(crate) mod jobs;
pub mod letter_bookmarks;
mod listeners;
mod mime_type;
mod mount_errors;
mod name_field;
mod native_fs;
mod navigation_history;
pub(crate) mod network_discovery;
pub mod network_error;
mod operations;
mod path_match;
mod remote_download;
mod search;
mod transfer_action;
mod transport_security;

pub use strata_core::file_activity;
pub use strata_preview::services::*;

pub use actions::{
    ActionAvailability, ActionCatalog, ActionHandle, ActionLoadFailure, ActionProgram,
    ActionRegistry, ActionScript, ActionStoreError, ActionWriteRequest, MatchedAction,
};
pub use dropped_content::{
    DroppedFile, MAX_DROPPED_FILE_BYTES, WebLink, has_link_extension, save_dropped_files,
    save_new_file,
};
pub use file_source::{
    DirectoryChange, DirectoryEvent, DirectoryRequest, DirectoryStamp, FileSource, LoadHandle,
    LocationValidationError, MetadataOutcome, MetadataRequest, MetadataUpdate, MountToken,
    NETWORK_SHARE_SCHEMES, RemoteMountEvent, RequestId, Responsiveness, StampAnswer,
    UriCredentials, WatchRequest, Watching, backend_unavailable_message, is_network_share,
    remote_mount_root, sanitize_uri_credentials, validate_uri_credentials,
};
pub use file_source::{
    INVALID_NAME_REASON, UNEXPECTED_SYSTEM_ERROR, describes_refused_credentials, error_detail,
    gio_backend_error_message, gio_device_error_message, gio_error_detail, gio_error_message,
    io_error_detail, io_error_message, sanitize_diagnostic_target, sanitize_failure_message,
    system_error_text,
};
pub use item_identity::{Attributes, Evidence, IdentityTraits, InodeNumbers, ItemIdentity, Proof};
pub use jobs::{
    ActionEventSink, ActionRunEvent, ActionRunRequest, ActionRunner, CancelHandle,
    InvocationSource, JobId, JobRequest, JobService, JobSnapshot, JobStatus, ScriptProgress,
    expand_command_arguments,
};
pub use listeners::{ListenerGuard, Listeners};
pub use mime_type::{
    EntryType, FOLDER_TYPE_NAME, OTHER_TYPE_NAME, entry_type, entry_type_description_for_name,
    entry_type_for_name, mime_description_rc,
};
pub use mount_errors::{
    MountStrategy, log_mount_finished, log_mount_started, mount_error_is_authentication_failure,
    mount_error_is_cancelled, mount_failure_message, mount_result_is_ok,
    share_disconnect_failure_message, trust_question_result,
};
pub use name_field::{Naming, name_field_error, rename_stem_end};
pub(crate) use native_fs::{
    is_hidden_name, link_target_kind, listed_kind, native_hidden_names, native_kind, symlink_kind,
};
pub use navigation_history::NavigationHistory;
pub use network_discovery::{
    NetworkDiscovery, is_network_root, network_blocked_message, network_failure_message,
};
pub use operations::{
    ArchiveFormat, ArchiveMembers, CancelledOperation, CompressRequest, CreateDirectoryRequest,
    CreateFileRequest, DeleteBlocker, DeleteRequest, ExtractRequest, Holder, KeptCause, KeptItem,
    LeftoverInside, MoveRecord, NameMode, OperationEvent, OperationProvider, OperationRequestId,
    PasswordFailure, PasteItem, PasteRequest, PlaceEntryRequest, PlacedSnapshot, RecoverRequest,
    RenameCause, RenameRecord, RenameRequest, RenamedItem, ReplacedOriginal, RestoreRequest,
    RestoreSource, RestoreTrashItem, ReviewedLeftover, ShownName, SkippedItem, SpecialKind,
    TransferConflict, TransferReport, TypedPath, UndoCopyRequest, UndoMergeRequest, UndoMoveItem,
    UndoMoveRequest, UndoRenameRequest, validate_basename,
};
pub use path_match::{PathMatcher, PathQuery};
pub use remote_download::{
    RemoteDownload, download_remote, prune_stale_downloads, remote_file_name, remote_file_url,
};
pub use search::{
    RESULT_LIMIT as SEARCH_RESULT_LIMIT, RenameScope, rebase_search_indexes,
    refresh_search_indexes_for_directory, refresh_search_indexes_for_rename,
};
pub use search::{
    RefusedFolders, SearchCoverage, SearchEvent, SearchExclusions, SearchHandle, SearchItem,
    SearchLimits, filter_name_matches, filter_query_allows_typos, fold_for_search, index_filter,
    index_folder_paths, index_paths, index_trees_with_exclusions, is_uri_path,
};
pub use transfer_action::{
    CrossVolumeDropStrategy, DropActionInput, DropCommit, DropOverride, TransferKind,
    VolumeIdentity, VolumeRelation, drop_commit, transferable_drop_sources, volume_relation,
};
pub use transport_security::{PlaintextEndpoint, plaintext_endpoint_to_confirm};

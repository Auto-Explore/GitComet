use self::cache::{
    AllBranchesTipsCacheEntry, FOLLOWED_NAMES_CACHE_COMMIT_LIMIT, FOLLOWED_NAMES_CACHE_LIMIT,
    FollowedNames, LOG_FILE_FOLLOW_CACHE_LIMIT, LOG_PAGE_CACHE_LIMIT, LOG_PAGE_CACHE_ROW_LIMIT,
    LOG_PAGED_TOPO_WALK_CACHE_LIMIT, LOG_PAGED_WALK_CACHE_LIMIT, LogFileFollowCacheEntry,
    LogFileFollowCacheKey, LogPageCacheEntry, LogPageCacheKey, LogPageSeed, LogPagedWalk,
    LogPagedWalkCacheEntry, LogPagedWalkFilter, LogPagedWalkState,
};
use super::history::gix_head_id_or_none;
use super::{GixRepo, ShallowSnapshot, bstr_to_arc_str, object_id_from_commit_id, oid_to_arc_str};
use crate::util::{
    bytes_to_text_preserving_utf8, parse_git_log_pretty_records_from_reader,
    path_buf_from_git_bytes, run_git_capture, run_git_parsed_stdout_cancellable,
    unix_seconds_to_system_time, unix_seconds_to_system_time_or_epoch,
};
use gitcomet_core::domain::{
    Commit, CommitDetails, CommitFileChange, CommitId, CommitParentIds, HistoryFocus,
    HistoryFocusSet, HistoryMode, LogCursor, LogPage, RecentCommitMessage, ReflogEntry, StashEntry,
    is_empty_tree_id,
};
use gitcomet_core::error::{Error, ErrorKind, GitFailure, GitFailureId};
use gitcomet_core::services::{CancellationToken, LogChunk, Result};
use gix::bstr::ByteSlice as _;
use gix::objs::FindExt as _;
use gix::traverse::commit::simple::CommitTimeOrder;
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod authors;
pub(in crate::repo) mod cache;
mod changed_lines;
mod changed_paths;
mod commit_stats;
mod decode;
mod extend;
mod follow;
mod index;
mod read_ahead;
mod reflog;
mod replay;
mod repo_impl;
mod snapshot;
mod topology;
mod walk;

pub(super) use changed_lines::blob_at;
pub(super) use commit_stats::*;
pub(super) use decode::*;
pub(super) use extend::extend_history_index;
pub(super) use index::HistoryQuery;
pub(super) use reflog::*;
pub(super) use replay::ReplayOrder;
pub(super) use repo_impl::find_commit_by_id;
pub(super) use topology::TopologyCache;
pub(super) use walk::*;

#[cfg(test)]
mod tests;

// Core re-exports gitcomet-base's modules at `gitcomet_core::` paths.
pub use gitcomet_base::{
    environment, fs_utils, history_perf, identity, op_trace, panic, platform, startup_trace,
};

pub mod annex;
pub mod auth;
pub mod branch_name;
pub mod branch_ops;
pub mod command_words;
pub mod commit_message;
pub mod conflict_labels;
pub mod conflict_output;
pub mod conflict_session;
pub mod diff;
pub mod diff_engine;
pub mod domain;
pub mod edit_signature;
pub mod error;
pub mod external_tool;
pub mod file_diff;
pub mod filesystem;
pub mod git_flow;
pub mod git_operation;
pub mod git_ops_trace;
pub mod git_progress;
pub mod gitattributes;
pub mod gitignore;
pub mod hex;
pub mod history_find;
pub mod history_index;
pub mod large_file_tools;
pub mod large_files;
pub mod layout_diff;
pub mod lexical;
pub mod lfs;
pub mod merge;
pub mod merge_extraction;
pub mod mergetool_trace;
mod myers;
pub mod partial_patch;
pub mod patch_action;
pub mod path_utils;
pub mod permalink;
pub mod process;
pub mod remote_url;
pub mod services;
pub mod signing_tools;
pub mod squash;
pub mod ssh_config;
pub mod startup_exit;
pub mod stash;
pub mod submodule_checkout;
pub mod submodule_push;
pub mod text_format;
pub mod text_search;
pub mod text_utils;
pub mod url_encoding;
pub mod word_diff;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

pub mod tag_push;

pub mod commit_identity;

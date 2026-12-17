//! The UI kit's components plus the host's domain components.

pub use gitcomet_ui_kit::components::*;

mod commit_link_menu;
mod large_file_chip;
#[cfg(test)]
mod resize_grip_tests;
mod search_toggles;

pub use super::commit_message_text::interactive_commit_message;
pub use commit_link_menu::{CommitLinkMenu, LinkTarget, MessageLink};
pub use large_file_chip::large_file_chip;
#[allow(unused_imports)]
pub use large_file_chip::{LargeFileChipTone, large_file_chip_label};
pub use search_toggles::{search_options, search_toggles};

use super::{CheckState, StashSeed};
use gitcomet_core::stash::{StashSelection, StashSnapshot, StashSplitError};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Selection {
    pub files: BTreeMap<PathBuf, StashSelection>,
    pub errors: BTreeMap<PathBuf, StashSplitError>,
}

impl Selection {
    pub fn from_seed(seed: StashSeed, snapshot: &StashSnapshot) -> Self {
        let whole = |path: &PathBuf| (path.clone(), StashSelection::Whole);
        let files = match seed {
            StashSeed::All => snapshot.files.keys().map(whole).collect(),
            StashSeed::Selected { paths, .. } => paths
                .as_slice()
                .iter()
                .filter(|path| snapshot.files.contains_key(*path))
                .map(whole)
                .collect(),
        };
        Self {
            files,
            errors: BTreeMap::new(),
        }
    }

    pub fn file_state(&self, path: &Path) -> CheckState {
        match self.files.get(path) {
            None => CheckState::Clear,
            Some(StashSelection::Whole) => CheckState::Checked,
            Some(StashSelection::Partial { .. }) => CheckState::Mixed,
        }
    }

    pub fn toggle_file(&mut self, path: &Path) {
        self.errors.remove(path);
        if self.file_state(path) == CheckState::Checked {
            self.files.remove(path);
        } else {
            self.files.insert(path.to_owned(), StashSelection::Whole);
        }
    }
}

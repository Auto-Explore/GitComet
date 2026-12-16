use super::{CheckState, DiffArea, StashSeed};
use gitcomet_core::diff::AnnotatedDiffLine;
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::patch_action::SourceLineSelection;
use gitcomet_core::stash::{StashDiff, StashLines, StashSelection, StashSnapshot, StashSplitError};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

    pub fn row_state(&self, path: &Path, area: DiffArea, rows: &[AnnotatedDiffLine]) -> CheckState {
        let Some(StashSelection::Partial { lines, .. }) = self.files.get(path) else {
            return self.file_state(path);
        };
        let mut some = false;
        let mut all = true;
        for row in rows.iter().filter(|row| changed(row)) {
            let checked = lines.area(area).contains(row);
            some |= checked;
            all &= checked;
        }
        if all {
            CheckState::Checked
        } else if some {
            CheckState::Mixed
        } else {
            CheckState::Clear
        }
    }

    pub fn toggle_rows(
        &mut self,
        path: &Path,
        diff: &Arc<StashDiff>,
        all: &StashLines,
        area: DiffArea,
        rows: &[AnnotatedDiffLine],
    ) {
        let select = self.row_state(path, area, rows) != CheckState::Checked;
        self.errors.remove(path);
        let mut lines = match self.files.remove(path) {
            Some(StashSelection::Whole) => all.clone(),
            Some(StashSelection::Partial { lines, .. }) => lines,
            None => StashLines::default(),
        };
        set_rows(lines.area_mut(area), rows, select);
        if lines == StashLines::default() {
            return;
        }
        let selection = if lines == *all {
            StashSelection::Whole
        } else {
            if let Err(error) = diff.partition(&lines) {
                self.errors.insert(path.to_owned(), error);
            }
            StashSelection::Partial {
                diff: Arc::clone(diff),
                lines,
            }
        };
        self.files.insert(path.to_owned(), selection);
    }
}

fn changed(row: &AnnotatedDiffLine) -> bool {
    matches!(
        (row.kind, row.old_line, row.new_line),
        (DiffLineKind::Add, _, Some(_)) | (DiffLineKind::Remove, Some(_), _)
    )
}

pub(super) fn selectable_rows(
    rows: &[AnnotatedDiffLine],
    source: usize,
) -> Option<&[AnnotatedDiffLine]> {
    let row = rows.get(source)?;
    if row.kind == DiffLineKind::Hunk {
        let rest = &rows[source + 1..];
        let end = rest
            .iter()
            .position(|row| row.kind == DiffLineKind::Hunk)
            .unwrap_or(rest.len());
        return rest[..end].iter().any(changed).then_some(&rest[..end]);
    }
    changed(row).then_some(std::slice::from_ref(row))
}

fn set_rows(lines: &mut SourceLineSelection, rows: &[AnnotatedDiffLine], select: bool) {
    for row in rows {
        let (numbers, line) = match (row.kind, row.old_line, row.new_line) {
            (DiffLineKind::Remove, Some(n), _) => (&mut lines.old, n),
            (DiffLineKind::Add, _, Some(n)) => (&mut lines.new, n),
            _ => continue,
        };
        if select {
            numbers.insert(line);
        } else {
            numbers.remove(&line);
        }
    }
}

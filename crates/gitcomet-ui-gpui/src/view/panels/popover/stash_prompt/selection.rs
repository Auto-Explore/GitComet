use super::{CheckState, DiffArea, PopoverHost, StashSeed};
use gitcomet_core::diff::AnnotatedDiffLine;
use gitcomet_core::domain::DiffLineKind;
use gitcomet_core::error::ErrorKind;
use gitcomet_core::patch_action::SourceLineSelection;
use gitcomet_core::services::{CancellationToken, GitRepository};
use gitcomet_core::stash::{
    StashDiff, StashFile, StashLines, StashSelection, StashSnapshot, StashSplitError,
};
use gitcomet_state::model::Loadable;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Selection {
    files: BTreeMap<PathBuf, Choice>,
    pub errors: BTreeMap<PathBuf, String>,
}

enum Choice {
    Whole,
    Side(DiffArea),
    Lines { patch: Patch, selected: StashLines },
}

impl Choice {
    fn partial(patch: Patch, selected: StashLines) -> (Self, Option<String>) {
        let error = patch
            .diff
            .partition(&selected)
            .err()
            .map(|error| error.to_string());
        (Self::Lines { patch, selected }, error)
    }

    fn resolve_side(
        repo: Option<&dyn GitRepository>,
        path: &Path,
        file: &StashFile,
        area: DiffArea,
        token: &CancellationToken,
    ) -> (Self, Option<String>) {
        let result = repo
            .ok_or_else(|| "Repository unavailable.".to_string())
            .and_then(|repo| Patch::load(repo, path, file, token))
            .and_then(|patch| patch.ok_or_else(|| StashSplitError::WholeFile.to_string()));
        match result {
            Ok(patch) => {
                let selected = patch.side(area);
                Self::partial(patch, selected)
            }
            Err(error) => (
                Self::Side(area),
                Some(format!("{error} Select both sections or neither.")),
            ),
        }
    }
}

#[derive(Clone)]
pub(super) struct Patch {
    pub diff: Arc<StashDiff>,
    pub all: Arc<StashLines>,
}

impl Patch {
    /// A valid whole-file change has no line controls. Keep read errors and
    /// stale comparisons distinct so a preview cannot conceal them.
    pub fn load(
        repo: &dyn GitRepository,
        path: &Path,
        file: &StashFile,
        cancellation: &CancellationToken,
    ) -> Result<Option<Self>, String> {
        if !file.supports_lines() {
            return Ok(None);
        }
        let diff = match StashDiff::load(repo, path, file, cancellation) {
            Ok(diff) => diff,
            Err(error) if matches!(error.kind(), ErrorKind::Unsupported(_)) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let all = match diff.all_lines() {
            Ok(all) => all,
            Err(StashSplitError::WholeFile) => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        Ok(Some(Self {
            diff: Arc::new(diff),
            all: Arc::new(all),
        }))
    }

    fn side(&self, area: DiffArea) -> StashLines {
        let mut lines = StashLines::default();
        *lines.area_mut(area) = self.all.area(area).clone();
        lines
    }
}

fn line_count(lines: &SourceLineSelection) -> usize {
    lines.old.len() + lines.new.len()
}

impl Selection {
    pub fn from_seed(seed: StashSeed, snapshot: &StashSnapshot) -> Self {
        let mut selection = Self::default();
        match seed {
            StashSeed::All => {
                selection.files = snapshot
                    .files
                    .keys()
                    .map(|path| (path.clone(), Choice::Whole))
                    .collect();
            }
            StashSeed::Selected { area, paths, .. } => {
                for path in paths.as_slice() {
                    let Some(file) = snapshot.files.get(path) else {
                        continue;
                    };
                    let present = match area {
                        DiffArea::Staged => file.staged.is_some(),
                        DiffArea::Unstaged => file.unstaged.is_some(),
                    };
                    if present {
                        selection.set_area(path, file, area, true, None);
                    }
                }
            }
            StashSeed::Commit { .. } => {
                for (path, file) in &snapshot.files {
                    if file.staged.is_some() {
                        selection.set_area(path, file, DiffArea::Staged, true, None);
                    }
                }
            }
        }
        selection
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn all_whole(&self) -> bool {
        self.files
            .values()
            .all(|choice| matches!(choice, Choice::Whole))
    }

    pub fn paths(&self) -> impl Iterator<Item = &PathBuf> {
        self.files.keys()
    }

    pub fn remove(&mut self, path: &Path) {
        self.files.remove(path);
        self.errors.remove(path);
    }

    pub fn disabled_reason(&self) -> Option<&'static str> {
        if self.files.is_empty() {
            return Some("Select changes.");
        }
        if !self.errors.is_empty() {
            return Some("Some selected changes could not be read. Refresh or deselect them.");
        }
        self.files
            .values()
            .any(|entry| matches!(entry, Choice::Side(_)))
            .then_some("Wait for the selected changes to load.")
    }

    pub fn selected(&self) -> Option<BTreeMap<PathBuf, StashSelection>> {
        self.files
            .iter()
            .map(|(path, choice)| {
                let item = match choice {
                    Choice::Whole => StashSelection::Whole,
                    Choice::Side(_) => return None,
                    Choice::Lines { patch, selected } => StashSelection::Partial {
                        diff: Arc::clone(&patch.diff),
                        lines: selected.clone(),
                    },
                };
                Some((path.clone(), item))
            })
            .collect()
    }

    pub fn patch(&self, path: &Path) -> Option<&Patch> {
        match self.files.get(path) {
            Some(Choice::Lines { patch, .. }) => Some(patch),
            _ => None,
        }
    }

    pub fn file_state(&self, path: &Path) -> CheckState {
        match self.files.get(path) {
            None => CheckState::Clear,
            Some(Choice::Whole) => CheckState::Checked,
            Some(_) => CheckState::Mixed,
        }
    }

    pub fn counts(&self, path: &Path, area: DiffArea) -> Option<(usize, usize)> {
        let Choice::Lines { patch, selected } = self.files.get(path)? else {
            return None;
        };
        Some((
            line_count(selected.area(area)),
            line_count(patch.all.area(area)),
        ))
    }

    pub fn area_state(&self, path: &Path, area: DiffArea) -> CheckState {
        match self.files.get(path) {
            None => CheckState::Clear,
            Some(Choice::Whole) => CheckState::Checked,
            Some(Choice::Side(side)) => {
                if *side == area {
                    CheckState::Checked
                } else {
                    CheckState::Clear
                }
            }
            Some(Choice::Lines { patch, selected }) => {
                let count = line_count(selected.area(area));
                if count == 0 {
                    CheckState::Clear
                } else if count == line_count(patch.all.area(area)) {
                    CheckState::Checked
                } else {
                    CheckState::Mixed
                }
            }
        }
    }

    pub fn set_area(
        &mut self,
        path: &Path,
        file: &StashFile,
        area: DiffArea,
        select: bool,
        preview: Option<&Patch>,
    ) {
        let target = if select {
            CheckState::Checked
        } else {
            CheckState::Clear
        };
        if self.area_state(path, area) == target {
            return;
        }
        self.errors.remove(path);
        let other = match area {
            DiffArea::Staged => DiffArea::Unstaged,
            DiffArea::Unstaged => DiffArea::Staged,
        };
        let other_state = self.area_state(path, other);
        let both = file.staged.is_some() && file.unstaged.is_some();
        let choice = self.files.remove(path);
        if select && (!both || other_state == CheckState::Checked) {
            self.files.insert(path.to_owned(), Choice::Whole);
        } else if both && (select || other_state != CheckState::Clear) {
            let side = if select { area } else { other };
            if let Some(Choice::Lines {
                patch,
                mut selected,
            }) = choice
            {
                *selected.area_mut(area) = if select {
                    patch.all.area(area).clone()
                } else {
                    Default::default()
                };
                self.save_lines(path, patch, selected);
            } else if let Some(patch) = preview {
                self.save_lines(path, patch.clone(), patch.side(side));
            } else {
                self.files.insert(path.to_owned(), Choice::Side(side));
            }
        }
    }

    pub fn row_state(&self, path: &Path, area: DiffArea, rows: &[AnnotatedDiffLine]) -> CheckState {
        let Some(Choice::Lines { selected, .. }) = self.files.get(path) else {
            return self.area_state(path, area);
        };
        let mut some = false;
        let mut all = true;
        for row in rows.iter().filter(|row| changed(row)) {
            let checked = selected.area(area).contains(row);
            some |= checked;
            all &= checked;
            if some && !all {
                return CheckState::Mixed;
            }
        }
        if all {
            CheckState::Checked
        } else {
            CheckState::Clear
        }
    }

    pub fn toggle_rows(
        &mut self,
        path: &Path,
        patch: &Patch,
        area: DiffArea,
        rows: &[AnnotatedDiffLine],
    ) {
        let select = self.row_state(path, area, rows) != CheckState::Checked;
        let mut lines = match self.files.remove(path) {
            Some(Choice::Whole) => (*patch.all).clone(),
            Some(Choice::Side(side)) => patch.side(side),
            Some(Choice::Lines { selected, .. }) => selected,
            None => StashLines::default(),
        };
        set_rows(lines.area_mut(area), rows, select);
        self.save_lines(path, patch.clone(), lines);
    }

    fn save_lines(&mut self, path: &Path, patch: Patch, selected: StashLines) {
        self.errors.remove(path);
        let item = if selected == StashLines::default() {
            self.files.remove(path);
            return;
        } else if selected == *patch.all {
            Choice::Whole
        } else {
            let (choice, error) = Choice::partial(patch, selected);
            if let Some(error) = error {
                self.errors.insert(path.to_owned(), error);
            }
            choice
        };
        self.files.insert(path.to_owned(), item);
    }
}

impl PopoverHost {
    pub(super) fn check_stash_sides(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(state) = self.stash_prompt.as_mut() else {
            return;
        };
        let Loadable::Ready(draft) = &mut state.draft else {
            return;
        };
        if draft.checking {
            return;
        }
        let pending: Vec<_> = draft
            .selection
            .files
            .iter()
            .filter_map(|(path, choice)| {
                let Choice::Side(area) = choice else {
                    return None;
                };
                (!draft.selection.errors.contains_key(path)).then(|| (path.clone(), *area))
            })
            .collect();
        if pending.is_empty() {
            return;
        }
        draft.checking = true;
        let request = self.store.repository_read(state.repo_id, state.lifetime);
        let snapshot = Arc::clone(&draft.snapshot);
        let cancellation = state.cancellation.clone();
        cx.spawn(async move |host, cx| {
            let Some(results) = request
                .run(cancellation.clone(), move |repo, token| {
                    let mut results = Vec::with_capacity(pending.len());
                    for (path, area) in pending {
                        if token.is_cancelled() {
                            break;
                        }
                        let file = &snapshot.files[&path];
                        let result = Choice::resolve_side(repo, &path, file, area, token);
                        results.push((path, area, result));
                    }
                    results
                })
                .await
            else {
                return;
            };
            let _ = host.update(cx, |host, cx| {
                if cancellation.is_cancelled() {
                    return;
                }
                let Some(state) = host.stash_prompt.as_mut() else {
                    return;
                };
                let Loadable::Ready(draft) = &mut state.draft else {
                    return;
                };
                draft.checking = false;
                for (path, area, (choice, error)) in results {
                    let Some(current) = draft.selection.files.get_mut(&path) else {
                        continue;
                    };
                    if !matches!(current, Choice::Side(side) if *side == area) {
                        continue;
                    }
                    *current = choice;
                    if let Some(error) = error {
                        draft.selection.errors.insert(path, error);
                    }
                }
                draft.notify_preview(cx);
                host.check_stash_sides(cx);
                cx.notify();
            });
        })
        .detach();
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
    paired: Option<usize>,
) -> Option<std::borrow::Cow<'_, [AnnotatedDiffLine]>> {
    use std::borrow::Cow;
    let row = rows.get(source)?;
    if let Some(other) = paired {
        return Some(Cow::Owned(vec![row.clone(), rows.get(other)?.clone()]));
    }
    if row.kind == DiffLineKind::Hunk {
        let rest = &rows[source + 1..];
        let end = rest
            .iter()
            .position(|row| row.kind == DiffLineKind::Hunk)
            .unwrap_or(rest.len());
        return rest[..end]
            .iter()
            .any(changed)
            .then_some(Cow::Borrowed(&rest[..end]));
    }
    changed(row).then_some(Cow::Borrowed(std::slice::from_ref(row)))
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

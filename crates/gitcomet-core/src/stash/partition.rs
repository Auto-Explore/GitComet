use super::{StashDiff, StashLines, StashSplit, StashSplitError, StashVersion};
use crate::domain::DiffArea;
use crate::patch_action::{
    DiffActionSnapshot, PatchActionError, SourceLineSelection, interleave_replacements,
    validated_patch_rows,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
struct Layer<'a> {
    index_only: BTreeSet<u32>,
    other_only: Vec<(usize, u32, &'a str)>,
    adds_file: bool,
    deletes_file: bool,
}

impl<'a> Layer<'a> {
    fn read(
        snapshot: Option<&'a DiffActionSnapshot>,
        area: DiffArea,
        index: &[&str],
    ) -> Result<Self, StashSplitError> {
        let Some(snapshot) = snapshot else {
            return Ok(Self::default());
        };
        let rows = validated_patch_rows(snapshot)?;
        let (rows, _) = interleave_replacements(&rows, &Default::default(), |_| true);
        let mut layer = Self::default();
        let other = match area {
            DiffArea::Staged => &snapshot.old,
            DiffArea::Unstaged => &snapshot.new,
        };
        let source: Vec<_> = other.split_inclusive('\n').collect();
        for row in rows {
            let (index_line, other_line) = match area {
                DiffArea::Staged => (row.new_line, row.old_line),
                DiffArea::Unstaged => (row.old_line, row.new_line),
            };
            match (index_line, other_line) {
                (Some(n), None) => {
                    layer.index_only.insert(n);
                }
                (None, Some(n)) => {
                    let line = n as usize - 1;
                    let gap = (line + layer.index_only.len())
                        .checked_sub(layer.other_only.len())
                        .ok_or(PatchActionError::Unmapped)?;
                    let text = source.get(line).ok_or(PatchActionError::Unmapped)?;
                    layer.other_only.push((gap, n, *text));
                }
                (None, None) => {
                    let header = row.text.as_ref();
                    if let Some(mode) = header
                        .strip_prefix("new file mode ")
                        .or_else(|| header.strip_prefix("deleted file mode "))
                        && !matches!(mode, "100644" | "100755")
                    {
                        return Err(StashSplitError::WholeFile);
                    }
                    layer.adds_file |= header.starts_with("new file mode ");
                    layer.deletes_file |= header.starts_with("deleted file mode ");
                    if ["old mode ", "new mode ", "rename ", "copy "]
                        .iter()
                        .any(|prefix| header.starts_with(prefix))
                    {
                        return Err(StashSplitError::WholeFile);
                    }
                }
                _ => {}
            }
        }
        if layer.index_only.is_empty() && layer.other_only.is_empty() {
            return Err(StashSplitError::WholeFile);
        }
        let mut reconstructed = String::new();
        let mut extra = layer.other_only.iter().peekable();
        for gap in 0..=index.len() {
            while let Some((_, _, text)) = extra.next_if(|(at, ..)| *at == gap) {
                reconstructed.push_str(text);
            }
            if let Some(text) = index.get(gap)
                && !layer.index_only.contains(&(gap as u32 + 1))
            {
                reconstructed.push_str(text);
            }
        }
        if reconstructed != other.as_ref() || extra.next().is_some() {
            return Err(PatchActionError::Unmapped.into());
        }
        Ok(layer)
    }

    fn other_lines(&self) -> BTreeSet<u32> {
        self.other_only.iter().map(|(_, line, _)| *line).collect()
    }

    fn exists(&self, before: bool, text: &str) -> bool {
        !text.is_empty() || (before && !self.deletes_file)
    }
}

struct Changes<'a> {
    index: Vec<&'a str>,
    staged: Layer<'a>,
    unstaged: Layer<'a>,
}

#[derive(Default)]
struct RestoredLines {
    addition_for_removal: BTreeMap<u32, u32>,
    removal_for_addition: BTreeMap<u32, u32>,
}

impl<'a> Changes<'a> {
    fn read(diff: &'a StashDiff) -> Result<Self, StashSplitError> {
        let staged = diff.staged.as_ref().map(|s| s.new.as_ref());
        let unstaged = diff.unstaged.as_ref().map(|s| s.old.as_ref());
        if staged.zip(unstaged).is_some_and(|(a, b)| a != b) {
            return Err(PatchActionError::Stale.into());
        }
        let index: Vec<_> = staged
            .or(unstaged)
            .ok_or(PatchActionError::Empty)?
            .split_inclusive('\n')
            .collect();
        Ok(Self {
            staged: Layer::read(diff.staged.as_ref(), DiffArea::Staged, &index)?,
            unstaged: Layer::read(diff.unstaged.as_ref(), DiffArea::Unstaged, &index)?,
            index,
        })
    }

    fn all(&self) -> StashLines {
        StashLines {
            staged: SourceLineSelection {
                old: self.staged.other_lines(),
                new: self.staged.index_only.clone(),
            },
            unstaged: SourceLineSelection {
                old: self.unstaged.index_only.clone(),
                new: self.unstaged.other_lines(),
            },
        }
    }

    fn validate_overlap(&self, selected: &StashLines) -> Result<RestoredLines, StashSplitError> {
        let mut restored = RestoredLines::default();
        let mut cancelled = Vec::new();
        for &line in self
            .staged
            .index_only
            .intersection(&self.unstaged.index_only)
        {
            if selected.staged.new.contains(&line) != selected.unstaged.old.contains(&line) {
                return Err(StashSplitError::Overlap(line));
            }
            cancelled.push(line as usize);
        }
        if self.staged.other_only.is_empty() || self.unstaged.other_only.is_empty() {
            return Ok(restored);
        }
        let worktree_gap = |gap| gap - cancelled.partition_point(|&line| line <= gap);
        let mut removed = BTreeMap::new();
        for &(gap, line, text) in &self.staged.other_only {
            removed
                .entry((worktree_gap(gap), text))
                .or_insert_with(VecDeque::new)
                .push_back(line);
        }
        for &(gap, new, text) in &self.unstaged.other_only {
            if let Some(old) = removed
                .get_mut(&(worktree_gap(gap), text))
                .and_then(VecDeque::pop_front)
            {
                if selected.staged.old.contains(&old) != selected.unstaged.new.contains(&new) {
                    return Err(StashSplitError::Reintroduced { old, new });
                }
                restored.addition_for_removal.insert(old, new);
                restored.removal_for_addition.insert(new, old);
            }
        }
        Ok(restored)
    }

    fn worktree_edits(
        &self,
        restored: &RestoredLines,
    ) -> impl Iterator<Item = (usize, DiffArea, u32, &'a str)> {
        let mut removed = self.staged.other_only.iter().peekable();
        let mut added = self.unstaged.other_only.iter().peekable();
        std::iter::from_fn(move || {
            let take_old = match (removed.peek(), added.peek()) {
                (Some((a, old, _)), Some((b, new, _))) => {
                    if let Some(pair) = restored.addition_for_removal.get(old) {
                        pair <= new
                    } else if let Some(pair) = restored.removal_for_addition.get(new) {
                        old <= pair
                    } else if a == b {
                        let preceding = *a as u32;
                        let follows_replacement = self.unstaged.index_only.contains(&preceding);
                        let precedes_replacement =
                            self.staged.index_only.contains(&(preceding + 1));
                        !follows_replacement && !precedes_replacement
                    } else {
                        a < b
                    }
                }
                (Some(_), None) => true,
                (None, _) => false,
            };
            let (area, &(gap, line, text)) = if take_old {
                (DiffArea::Staged, removed.next()?)
            } else {
                (DiffArea::Unstaged, added.next()?)
            };
            Some((gap, area, line, text))
        })
    }

    fn version(
        &self,
        selected: &StashLines,
        restored: &RestoredLines,
        saved: bool,
    ) -> Result<StashVersion, StashSplitError> {
        let mut index = String::new();
        let mut worktree = String::new();
        let mut deleted = self.staged.other_only.iter().peekable();
        let mut edits = self.worktree_edits(restored).peekable();
        for gap in 0..=self.index.len() {
            while let Some((_, line, text)) = deleted.next_if(|(at, ..)| *at == gap) {
                if selected.staged.old.contains(line) != saved {
                    append(&mut index, text)?;
                }
            }
            while let Some((_, area, line, text)) = edits.next_if(|(at, ..)| *at <= gap) {
                let include = match area {
                    DiffArea::Staged => selected.staged.old.contains(&line) != saved,
                    DiffArea::Unstaged => selected.unstaged.new.contains(&line) == saved,
                };
                if include {
                    append(&mut worktree, text)?;
                }
            }
            let Some(text) = self.index.get(gap) else {
                break;
            };
            let line = gap as u32 + 1;
            if self.staged.index_only.contains(&line)
                && selected.staged.new.contains(&line) != saved
            {
                continue;
            }
            append(&mut index, text)?;
            if !self.unstaged.index_only.contains(&line)
                || selected.unstaged.old.contains(&line) != saved
            {
                append(&mut worktree, text)?;
            }
        }
        let indexed = self.staged.exists(!self.staged.adds_file, &index);
        Ok(StashVersion {
            index: indexed.then_some(index),
            worktree: self.unstaged.exists(indexed, &worktree).then_some(worktree),
        })
    }
}

fn append(output: &mut String, text: &str) -> Result<(), StashSplitError> {
    if !output.is_empty() && !output.ends_with('\n') {
        return Err(StashSplitError::FinalNewline);
    }
    output.push_str(text);
    Ok(())
}

impl StashDiff {
    pub fn all_lines(&self) -> Result<StashLines, StashSplitError> {
        Ok(Changes::read(self)?.all())
    }

    pub fn partition(&self, selected: &StashLines) -> Result<StashSplit, StashSplitError> {
        let changes = Changes::read(self)?;
        let all = changes.all();
        if *selected == StashLines::default() {
            return Err(PatchActionError::Empty.into());
        }
        for area in [DiffArea::Staged, DiffArea::Unstaged] {
            let sel = selected.area(area);
            let available = all.area(area);
            if !sel.old.is_subset(&available.old) || !sel.new.is_subset(&available.new) {
                return Err(PatchActionError::Stale.into());
            }
        }
        let restored = changes.validate_overlap(selected)?;
        Ok(StashSplit {
            saved: changes.version(selected, &restored, true)?,
            remaining: changes.version(selected, &restored, false)?,
        })
    }
}

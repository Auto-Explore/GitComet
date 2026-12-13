use super::*;

pub(super) fn patch_diff_content_signature(diff: &gitcomet_core::domain::Diff) -> u64 {
    use std::hash::Hasher;

    let mut hasher = FxHasher::default();
    hasher.write_usize(diff.lines.len());
    for line in diff.lines.iter() {
        let kind = match line.kind {
            gitcomet_core::domain::DiffLineKind::Header => 0,
            gitcomet_core::domain::DiffLineKind::Hunk => 1,
            gitcomet_core::domain::DiffLineKind::Add => 2,
            gitcomet_core::domain::DiffLineKind::Remove => 3,
            gitcomet_core::domain::DiffLineKind::Context => 4,
        };
        hasher.write_u8(kind);
        hasher.write_usize(line.text.len());
        hasher.write(line.text.as_ref().as_bytes());
        hasher.write_u8(u8::from(line.text.raw_bytes().ends_with(b"\r")));
    }
    hasher.finish()
}

pub(super) fn append_non_whitespace(text: &str, out: &mut String) {
    out.extend(text.chars().filter(|ch| !ch.is_whitespace()));
}

pub(super) fn diff_line_content_text(line: &gitcomet_core::domain::DiffLine) -> &str {
    match line.kind {
        gitcomet_core::domain::DiffLineKind::Add => {
            line.text.strip_prefix('+').unwrap_or(&line.text)
        }
        gitcomet_core::domain::DiffLineKind::Remove => {
            line.text.strip_prefix('-').unwrap_or(&line.text)
        }
        gitcomet_core::domain::DiffLineKind::Context => {
            line.text.strip_prefix(' ').unwrap_or(&line.text)
        }
        gitcomet_core::domain::DiffLineKind::Header | gitcomet_core::domain::DiffLineKind::Hunk => {
            &line.text
        }
    }
}

pub(super) fn is_unified_no_newline_marker(text: &str) -> bool {
    text.starts_with("\\ No newline")
}

pub(super) fn is_patch_diff_whitespace_group_line(line: &gitcomet_core::domain::DiffLine) -> bool {
    matches!(
        line.kind,
        gitcomet_core::domain::DiffLineKind::Remove | gitcomet_core::domain::DiffLineKind::Add
    ) || is_unified_no_newline_marker(&line.text)
}

#[cfg(test)]
pub(super) fn visual_line_kinds_for_patch_diff(
    diff: &gitcomet_core::domain::Diff,
    comparison: DiffComparison,
) -> Vec<gitcomet_core::domain::DiffLineKind> {
    patch_line_visuals(diff, comparison).0
}

fn patch_line_visuals(
    diff: &gitcomet_core::domain::Diff,
    comparison: DiffComparison,
) -> (Vec<gitcomet_core::domain::DiffLineKind>, Vec<bool>) {
    use gitcomet_core::domain::DiffLineKind as DK;

    let mut visual = diff.lines.iter().map(|line| line.kind).collect::<Vec<_>>();
    let mut case_only = Vec::new();
    let ignore_case = comparison.case == DiffCaseMode::Ignore;
    if ignore_case {
        neutralize_case_only_patch_pairs(
            diff,
            &mut visual,
            &mut case_only,
            comparison.whitespace == DiffWhitespaceMode::Ignore,
        );
    }
    if comparison.whitespace == DiffWhitespaceMode::Show {
        return (visual, case_only);
    }

    let mut ix = 0usize;
    while ix < diff.lines.len() {
        if !matches!(diff.lines[ix].kind, DK::Remove | DK::Add) {
            ix += 1;
            continue;
        }

        let group_start = ix;
        let mut old_stripped = String::new();
        let mut new_stripped = String::new();
        while ix < diff.lines.len() && is_patch_diff_whitespace_group_line(&diff.lines[ix]) {
            let line = &diff.lines[ix];
            match line.kind {
                DK::Remove => {
                    append_non_whitespace(diff_line_content_text(line), &mut old_stripped)
                }
                DK::Add => append_non_whitespace(diff_line_content_text(line), &mut new_stripped),
                DK::Context | DK::Header | DK::Hunk => {}
            }
            ix += 1;
        }

        let unchanged = if ignore_case {
            gitcomet_core::word_diff::eq_ignoring_case(&old_stripped, &new_stripped)
        } else {
            old_stripped == new_stripped
        };
        if unchanged {
            for kind in &mut visual[group_start..ix] {
                *kind = DK::Context;
            }
        }
    }

    (visual, case_only)
}

/// Case is ignored a line at a time. A run of removed lines pairs in order with
/// the added run after it, read across a no-newline marker as the whitespace
/// grouping does; a pair that differs only in case shows as context. A pair
/// whose final newline differs stays a change unless whitespace is ignored too.
fn neutralize_case_only_patch_pairs(
    diff: &gitcomet_core::domain::Diff,
    visual: &mut [gitcomet_core::domain::DiffLineKind],
    case_only: &mut Vec<bool>,
    ignore_final_newline: bool,
) {
    use gitcomet_core::domain::DiffLineKind as DK;

    let mut ix = 0usize;
    while ix < diff.lines.len() {
        if diff.lines[ix].kind != DK::Remove {
            ix += 1;
            continue;
        }
        let removed = PatchChangeSide::read(&diff.lines, ix, DK::Remove);
        let added = PatchChangeSide::read(&diff.lines, removed.end, DK::Add);
        ix = added.end;
        for (old_ix, new_ix) in removed.lines.clone().zip(added.lines.clone()) {
            let same_ending = removed.lacks_newline(old_ix) == added.lacks_newline(new_ix)
                && diff.lines[old_ix].text.raw_bytes().ends_with(b"\r")
                    == diff.lines[new_ix].text.raw_bytes().ends_with(b"\r");
            let old = diff_line_content_text(&diff.lines[old_ix]);
            let new = diff_line_content_text(&diff.lines[new_ix]);
            if (!same_ending && !ignore_final_newline)
                || !gitcomet_core::word_diff::eq_ignoring_case(old, new)
            {
                continue;
            }
            visual[old_ix] = DK::Context;
            visual[new_ix] = DK::Context;
            if same_ending && old != new {
                if case_only.is_empty() {
                    case_only.resize(diff.lines.len(), false);
                }
                case_only[old_ix] = true;
                case_only[new_ix] = true;
            }
        }
    }
}

/// A run of removed or added lines, with git's `\ No newline at end of file`
/// marker when one follows its last line.
struct PatchChangeSide {
    lines: std::ops::Range<usize>,
    /// Past the marker, if any.
    end: usize,
}

impl PatchChangeSide {
    fn read(
        lines: &[gitcomet_core::domain::DiffLine],
        start: usize,
        kind: gitcomet_core::domain::DiffLineKind,
    ) -> Self {
        let lines_end = start
            + lines[start..]
                .iter()
                .take_while(|line| line.kind == kind)
                .count();
        let marked = lines_end > start
            && lines
                .get(lines_end)
                .is_some_and(|line| is_unified_no_newline_marker(&line.text));
        Self {
            lines: start..lines_end,
            end: lines_end + usize::from(marked),
        }
    }

    fn lacks_newline(&self, ix: usize) -> bool {
        self.end > self.lines.end && ix + 1 == self.lines.end
    }
}

impl DiffRenderer {
    pub(super) fn rebuild_patch_visual_line_kinds_from_ready_diff(
        &mut self,
        diff: &gitcomet_core::domain::Diff,
    ) {
        (
            self.diff_visual_line_kind_for_src_ix,
            self.diff_case_only_for_src_ix,
        ) = patch_line_visuals(diff, self.diff_comparison());
    }

    pub(in crate::view) fn rebuild_patch_visual_line_kinds_from_current_diff(&mut self) {
        if let Some(provider) = &self.diff_row_provider {
            let diff = Arc::clone(&provider.diff);
            self.rebuild_patch_visual_line_kinds_from_ready_diff(&diff);
        } else {
            self.diff_visual_line_kind_for_src_ix = self.diff_line_kind_for_src_ix.clone();
            self.diff_case_only_for_src_ix.clear();
        }
    }

    pub(in crate::view) fn patch_diff_rows_slice(
        &self,
        start: usize,
        end: usize,
    ) -> Vec<AnnotatedDiffLine> {
        if let Some(provider) = self.diff_row_provider.as_ref() {
            provider.slice(start, end).collect()
        } else {
            let end = end.min(self.diff_cache.len());
            if start >= end {
                Vec::new()
            } else {
                self.diff_cache[start..end].to_vec()
            }
        }
    }

    pub(in crate::view) fn patch_diff_split_row_len(&self) -> usize {
        self.diff_split_row_provider
            .as_ref()
            .map(|provider| provider.len_hint())
            .unwrap_or_else(|| self.diff_split_cache.len())
    }

    pub(in crate::view) fn patch_diff_split_row(&self, row_ix: usize) -> Option<PatchSplitRow> {
        if let Some(provider) = self.diff_split_row_provider.as_ref() {
            provider.row(row_ix)
        } else {
            self.diff_split_cache.get(row_ix).cloned()
        }
    }

    pub(super) fn patch_split_visible_meta_from_source(&self) -> PatchSplitVisibleMeta {
        build_patch_split_visible_meta_from_src(
            self.diff_line_kind_for_src_ix.as_slice(),
            self.diff_visual_line_kind_for_src_ix.as_slice(),
            self.diff_click_kinds.as_slice(),
            self.diff_hide_unified_header_for_src_ix.as_slice(),
        )
    }

    pub(in crate::view) fn ensure_patch_diff_word_highlight_for_src_ix(&mut self, src_ix: usize) {
        use gitcomet_core::domain::DiffLineKind as DK;

        let len = self.patch_diff_row_len();
        if src_ix >= len {
            return;
        }
        if self.diff_word_highlights.len() != len {
            self.diff_word_highlights.resize(len, None);
        }
        if self
            .diff_word_highlights
            .get(src_ix)
            .and_then(Option::as_ref)
            .is_some()
        {
            return;
        }

        if self.patch_diff_row(src_ix).is_none() {
            return;
        }
        if !matches!(self.patch_visual_line_kind(src_ix), DK::Add | DK::Remove) {
            return;
        }

        let mut group_start = src_ix;
        while group_start > 0 {
            let Some(prev) = self.patch_diff_row(group_start.saturating_sub(1)) else {
                break;
            };
            if matches!(prev.kind, DK::Remove) {
                group_start = group_start.saturating_sub(1);
            } else {
                break;
            }
        }

        let mut ix = group_start;
        let mut removed: Vec<(usize, AnnotatedDiffLine)> = Vec::new();
        while ix < len {
            let Some(line) = self.patch_diff_row(ix) else {
                break;
            };
            if !matches!(line.kind, DK::Remove) {
                break;
            }
            removed.push((ix, line));
            ix += 1;
        }

        let mut added: Vec<(usize, AnnotatedDiffLine)> = Vec::new();
        while ix < len {
            let Some(line) = self.patch_diff_row(ix) else {
                break;
            };
            if !matches!(line.kind, DK::Add) {
                break;
            }
            added.push((ix, line));
            ix += 1;
        }

        let pairs = removed.len().min(added.len());
        for i in 0..pairs {
            let (old_ix, old_line) = &removed[i];
            let (new_ix, new_line) = &added[i];
            let (old_text, new_text) = (diff_content_text(old_line), diff_content_text(new_line));
            let (old_ranges, new_ranges) = match self.diff_case_mode {
                DiffCaseMode::Sensitive => capped_word_diff_ranges(old_text, new_text),
                DiffCaseMode::Ignore => capped_word_diff_ranges_ignoring_case(old_text, new_text),
            };
            if matches!(self.patch_visual_line_kind(*old_ix), DK::Remove) && !old_ranges.is_empty()
            {
                self.diff_word_highlights[*old_ix] = Some(old_ranges);
            }
            if matches!(self.patch_visual_line_kind(*new_ix), DK::Add) && !new_ranges.is_empty() {
                self.diff_word_highlights[*new_ix] = Some(new_ranges);
            }
        }

        for (old_ix, old_line) in removed.into_iter().skip(pairs) {
            let text = diff_content_text(&old_line);
            if matches!(self.patch_visual_line_kind(old_ix), DK::Remove) && !text.is_empty() {
                self.diff_word_highlights[old_ix] = Some(vec![Range {
                    start: 0,
                    end: text.len(),
                }]);
            }
        }
        for (new_ix, new_line) in added.into_iter().skip(pairs) {
            let text = diff_content_text(&new_line);
            if matches!(self.patch_visual_line_kind(new_ix), DK::Add) && !text.is_empty() {
                self.diff_word_highlights[new_ix] = Some(vec![Range {
                    start: 0,
                    end: text.len(),
                }]);
            }
        }
    }
}

//! Shared sidebar matching. The owner caches this object across paints; all
//! projections, highlights and bulk actions use the same compiled expression.
use super::branch_sidebar::BranchSidebarRow;
use super::worktree_checkouts::WorktreeCheckouts;
use gitcomet_core::text_search::{TextSearchMatcher, TextSearchOptions};
use std::collections::BTreeSet;

pub(super) struct SidebarSearch {
    pub query: String,
    pub matcher: TextSearchMatcher,
}

impl SidebarSearch {
    pub fn new(query: &str, options: TextSearchOptions) -> Self {
        Self {
            query: query.trim().to_owned(),
            matcher: TextSearchMatcher::new(query.trim(), options),
        }
    }

    /// Group matches include their subtree, even for an anchored expression.
    /// Full ref spellings avoid guessing the boundary of a slash-named remote.
    pub fn matches_ref(&self, name: &str) -> bool {
        self.matcher.is_empty()
            || self.matcher.is_match(name)
            || name.match_indices('/').any(|(end, _)| {
                self.matcher.is_match(&name[..end]) || self.matcher.is_match(&name[..=end])
            })
    }

    pub fn matches_remote(&self, remote: &str, name: &str) -> bool {
        self.matches_ref(&format!("{remote}/{name}"))
    }

    fn level(row: &BranchSidebarRow) -> (usize, bool) {
        match row {
            BranchSidebarRow::SectionHeader { .. }
            | BranchSidebarRow::ContributionHeader { .. }
            | BranchSidebarRow::WorktreesHeader { .. }
            | BranchSidebarRow::SubmodulesHeader { .. }
            | BranchSidebarRow::AnnexHeader { .. }
            | BranchSidebarRow::StashHeader { .. }
            | BranchSidebarRow::ShelfHeader { .. }
            | BranchSidebarRow::TagsHeader { .. } => (0, true),
            BranchSidebarRow::RemoteHeader { .. } | BranchSidebarRow::ContributionGroup { .. } => {
                (1, true)
            }
            BranchSidebarRow::ContributionItem { group: Some(_), .. } => (2, false),
            BranchSidebarRow::GroupHeader { depth, .. } => (usize::from(*depth) + 2, true),
            BranchSidebarRow::Branch { depth, .. } => (usize::from(*depth) + 2, false),
            _ => (1, false),
        }
    }

    pub(super) fn fold_results(rows: &mut Vec<BranchSidebarRow>, folded: &BTreeSet<String>) {
        let mut hidden_below = None;
        rows.retain_mut(|row| {
            let (level, _) = Self::level(row);
            if hidden_below.is_some_and(|parent| level > parent) {
                return false;
            }
            hidden_below = None;
            let Some(key) = super::sidebar_sticky::header_key(row) else {
                return true;
            };
            let closed = if level == 0 {
                super::branch_sidebar::is_section_folded(folded, key)
            } else {
                folded.contains(key.as_ref())
            };
            if closed {
                row.collapse();
                hidden_below = Some(level);
            }
            true
        });
    }

    /// Input rows have expanded ancestors. Retain only matches and their
    /// context, preserving loading/error rows rather than reporting no results.
    pub fn project(&self, rows: &[BranchSidebarRow]) -> Vec<BranchSidebarRow> {
        self.project_tree(rows, &WorktreeCheckouts::default())
    }

    pub(super) fn same_worktree_matches(
        &self,
        old: &WorktreeCheckouts,
        new: &WorktreeCheckouts,
    ) -> bool {
        if std::ptr::eq(old, new) || self.matcher.is_empty() {
            return true;
        }
        old.heads.len() == new.heads.len()
            && old.heads.iter().all(|(path, head)| {
                new.heads.get(path).is_some_and(|next| {
                    head == next
                        || self.matches_worktree(path, head.branch())
                            == self.matches_worktree(path, next.branch())
                })
            })
    }

    fn matches_worktree(
        &self,
        path: &std::path::Path,
        branch: Option<&gpui::SharedString>,
    ) -> bool {
        self.matcher.is_match(&path.to_string_lossy())
            || branch.is_some_and(|branch| self.matcher.is_match(branch))
    }

    pub(super) fn project_tree(
        &self,
        rows: &[BranchSidebarRow],
        checkouts: &WorktreeCheckouts,
    ) -> Vec<BranchSidebarRow> {
        if self.matcher.is_empty() {
            return rows
                .iter()
                .filter(|row| !matches!(row, BranchSidebarRow::SectionSpacer))
                .cloned()
                .collect();
        }
        if self.matcher.regex_error().is_some() {
            return Vec::new();
        }
        let mut keep = vec![false; rows.len()];
        let mut ancestors: Vec<(usize, usize)> = Vec::new();
        for (ix, row) in rows.iter().enumerate() {
            if matches!(row, BranchSidebarRow::SectionSpacer) {
                continue;
            }
            let (level, header) = Self::level(row);
            while ancestors.last().is_some_and(|(depth, _)| *depth >= level) {
                ancestors.pop();
            }
            if header {
                ancestors.push((level, ix));
                continue;
            }
            let matched = match row {
                BranchSidebarRow::Branch { name, .. } => self.matches_ref(name),
                BranchSidebarRow::WorktreeItem { path, branch, .. } => {
                    self.matches_worktree(path, checkouts.branch_at(path, branch.as_ref()))
                }
                BranchSidebarRow::SubmoduleItem { path, .. } => {
                    self.matcher.is_match(&path.to_string_lossy())
                }
                BranchSidebarRow::StashItem { stash, .. } => self
                    .matcher
                    .is_match(&format!("stash@{{{}}}: {}", stash.index, stash.key.message)),
                BranchSidebarRow::ShelfItem { title, branch, .. } => {
                    self.matcher.is_match(title)
                        || branch
                            .as_ref()
                            .is_some_and(|branch| self.matcher.is_match(branch))
                }
                BranchSidebarRow::TagItem { name, .. } => self.matcher.is_match(name),
                BranchSidebarRow::ContributionItem { search_text, .. } => {
                    self.matches_ref(search_text)
                }
                BranchSidebarRow::AnnexRepositoryItem { name, .. } => self.matcher.is_match(name),
                BranchSidebarRow::Placeholder { .. }
                | BranchSidebarRow::WorktreePlaceholder { .. }
                | BranchSidebarRow::SubmodulePlaceholder { .. }
                | BranchSidebarRow::AnnexPlaceholder { .. }
                | BranchSidebarRow::StashPlaceholder { .. }
                | BranchSidebarRow::ShelfPlaceholder { .. }
                | BranchSidebarRow::TagPlaceholder { .. } => true,
                _ => false,
            };
            if matched {
                keep[ix] = true;
                for (_, parent) in &ancestors {
                    keep[*parent] = true;
                }
            }
        }
        rows.iter()
            .zip(keep)
            .filter(|(_, keep)| *keep)
            .map(|(row, _)| row.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::branch_sidebar::{BranchMenuTarget, BranchSection};

    fn branch(name: &str) -> BranchSidebarRow {
        BranchSidebarRow::Branch {
            name: name.to_owned().into(),
            target: BranchMenuTarget::local(name),
            section: BranchSection::Local,
            depth: 0,
            muted: false,
            divergence_ahead: None,
            divergence_behind: None,
            upstream: crate::view::branch_sidebar::SidebarUpstream::Untracked,
            is_head: false,
            is_upstream: false,
            committed_at: None,
        }
    }

    #[allow(clippy::single_range_in_vec_init)]
    #[test]
    fn options_groups_and_highlights_use_one_matcher() {
        let mut options = TextSearchOptions::default();
        let search = SidebarSearch::new("release", options);
        assert_eq!(
            search
                .project(&[branch("Release/v1"), branch("prerelease")])
                .len(),
            2
        );
        options.match_case = true;
        assert_eq!(
            SidebarSearch::new("release", options)
                .project(&[branch("Release/v1"), branch("prerelease")])
                .len(),
            1
        );
        options.whole_word = true;
        assert!(
            SidebarSearch::new("release", options)
                .project(&[branch("Release/v1"), branch("prerelease")])
                .is_empty()
        );
        options.regex = true;
        let search = SidebarSearch::new(r"^origin/release/$", options);
        assert!(search.matches_remote("origin", "release/v1"));
        assert!(!search.matches_remote("upstream", "release/v1"));
        assert!(!search.matches_remote("origin", "prerelease/v1"));
        let search = SidebarSearch::new(
            r"topic-\d+$",
            TextSearchOptions {
                regex: true,
                ..Default::default()
            },
        );
        let mut ranges = Vec::new();
        search
            .matcher
            .find_ranges_into("origin/topic-123", &mut ranges, 16);
        assert_eq!(ranges, [7..16]);
        let invalid = SidebarSearch::new(
            "[",
            TextSearchOptions {
                regex: true,
                ..Default::default()
            },
        );
        assert!(invalid.matcher.regex_error().is_some());
        assert!(invalid.project(&[branch("[")]).is_empty());
    }

    #[test]
    fn auxiliary_paths_and_stash_labels_are_searchable() {
        let rows = [
            BranchSidebarRow::WorktreeItem {
                path: "/tmp/project-sandbox".into(),
                branch: Some("topic/release".into()),
                detached: false,
                is_active: false,
            },
            BranchSidebarRow::SubmoduleItem {
                path: "vendor/release".into(),
                status: gitcomet_core::domain::SubmoduleStatus::UpToDate,
                recorded_head: gitcomet_core::domain::CommitId("a".into()),
                checked_out_head: None,
                branch: None,
                nested: false,
                sync: None,
            },
            BranchSidebarRow::StashItem {
                stash: crate::view::test_support::stash_target(
                    12,
                    "s",
                    "On main: release work",
                    None,
                ),
                title: "release work".into(),
                branch: Some("main".into()),
            },
        ];
        assert_eq!(
            SidebarSearch::new("release", Default::default())
                .project(&rows)
                .len(),
            3
        );
        assert_eq!(
            SidebarSearch::new("sandbox", Default::default())
                .project(&rows)
                .len(),
            1
        );
        assert!(matches!(
            SidebarSearch::new("stash@{12}", Default::default())
                .project(&rows)
                .as_slice(),
            [BranchSidebarRow::StashItem { .. }]
        ));
    }

    #[test]
    fn tag_names_are_searchable() {
        let tag = |name: &str| BranchSidebarRow::TagItem {
            name: name.to_string().into(),
            target: gitcomet_core::domain::CommitId("t".into()),
            created: None,
        };
        let rows = [tag("v1.2.0"), tag("nightly")];
        assert!(matches!(
            SidebarSearch::new("v1.2", Default::default())
                .project(&rows)
                .as_slice(),
            [BranchSidebarRow::TagItem { name, .. }] if name.as_ref() == "v1.2.0"
        ));
    }
}

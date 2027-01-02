//! What the repository search panel asks for: the date range, the scope and
//! the query they make. Pure logic, so it is tested without a window.

use gitcomet_core::commit_search::{CommitSearchQuery, CommitSearchQueryError};
use gitcomet_state::repo_search::RepoSearchState;
use gitcomet_text::date_time::Timezone;
use std::path::PathBuf;

const DAY: i64 = 24 * 60 * 60;

/// Which commit dates the search covers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum DateRange {
    #[default]
    AnyTime,
    Today,
    Last7Days,
    Last30Days,
    /// Start and end dates typed as `YYYY-MM-DD`; the end day is included.
    Custom,
}

impl DateRange {
    pub(in crate::view) const ALL: [Self; 5] = [
        Self::AnyTime,
        Self::Today,
        Self::Last7Days,
        Self::Last30Days,
        Self::Custom,
    ];

    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::AnyTime => "Any time",
            Self::Today => "Today",
            Self::Last7Days => "Last 7 days",
            Self::Last30Days => "Last 30 days",
            Self::Custom => "Custom",
        }
    }

    pub(in crate::view) fn key(self) -> &'static str {
        match self {
            Self::AnyTime => "any",
            Self::Today => "today",
            Self::Last7Days => "7d",
            Self::Last30Days => "30d",
            Self::Custom => "custom",
        }
    }

    /// `(since, until)` in Unix seconds: since inclusive, until exclusive.
    /// Days start at local midnight in `timezone`.
    pub(in crate::view) fn bounds(
        self,
        now: i64,
        timezone: Timezone,
        start: &str,
        end: &str,
    ) -> Result<(Option<i64>, Option<i64>), &'static str> {
        let today = local_day_start(now, timezone);
        let days_back = |days: i64| Ok((Some(today - (days - 1) * DAY), None));
        match self {
            Self::AnyTime => Ok((None, None)),
            Self::Today => days_back(1),
            Self::Last7Days => days_back(7),
            Self::Last30Days => days_back(30),
            Self::Custom => {
                let since = optional_day(start, timezone, "Type the start date as YYYY-MM-DD.")?;
                let until = optional_day(end, timezone, "Type the end date as YYYY-MM-DD.")?
                    .map(|day| day + DAY);
                if since.is_none() && until.is_none() {
                    return Err("Type a start date, an end date, or both.");
                }
                if let (Some(since), Some(until)) = (since, until)
                    && until <= since
                {
                    return Err(CommitSearchQueryError::EndBeforeStart.message());
                }
                Ok((since, until))
            }
        }
    }
}

fn optional_day(
    text: &str,
    timezone: Timezone,
    error: &'static str,
) -> Result<Option<i64>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    parse_day(text, timezone).map(Some).ok_or(error)
}

/// Local midnight of the day holding `now`.
fn local_day_start(now: i64, timezone: Timezone) -> i64 {
    let offset = timezone.offset_seconds_at(now);
    let local = now + offset;
    local - local.rem_euclid(DAY) - offset
}

/// Local midnight of `YYYY-MM-DD`.
pub(in crate::view) fn parse_day(text: &str, timezone: Timezone) -> Option<i64> {
    let mut parts = text.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: i64 = parts.next()?.parse().ok()?;
    let day: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
    {
        return None;
    }
    let midnight_utc = days_from_civil(year, month, day) * DAY;
    // The offset at that moment, which is right except within a DST change.
    Some(midnight_utc - timezone.offset_seconds_at(midnight_utc))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Which repositories the search covers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(in crate::view) enum SearchScope {
    #[default]
    OpenTabs,
    AllRepositories,
    Chosen,
}

impl SearchScope {
    pub(in crate::view) const ALL: [Self; 3] =
        [Self::OpenTabs, Self::AllRepositories, Self::Chosen];

    pub(in crate::view) fn label(self) -> &'static str {
        match self {
            Self::OpenTabs => "Open tabs",
            Self::AllRepositories => "All repositories",
            Self::Chosen => "Choose…",
        }
    }

    pub(in crate::view) fn key(self) -> &'static str {
        match self {
            Self::OpenTabs => "open",
            Self::AllRepositories => "all",
            Self::Chosen => "chosen",
        }
    }
}

/// Every repository the window knows: open tabs first, then each saved
/// workspace's repositories, then pinned and recent ones, without repeats.
pub(in crate::view) fn known_repositories<'a>(
    open: impl IntoIterator<Item = &'a PathBuf>,
    workspaces: impl IntoIterator<Item = &'a PathBuf>,
    pinned: &'a [PathBuf],
    recent: &'a [PathBuf],
) -> Vec<PathBuf> {
    let mut known: Vec<PathBuf> = Vec::new();
    for path in open
        .into_iter()
        .chain(workspaces)
        .chain(pinned)
        .chain(recent)
    {
        if !known.contains(path) {
            known.push(path.clone());
        }
    }
    known
}

/// The query the panel's fields make, or why they make none.
pub(in crate::view) fn build_query(
    term: &str,
    range: DateRange,
    now: i64,
    timezone: Timezone,
    start: &str,
    end: &str,
) -> Result<CommitSearchQuery, &'static str> {
    let (since, until) = range.bounds(now, timezone, start, end)?;
    let query = CommitSearchQuery {
        since,
        until,
        ..CommitSearchQuery::new(term)
    };
    query.validate().map_err(CommitSearchQueryError::message)?;
    Ok(query)
}

/// "Commits: 14 · Matching repositories: 3", and how the search stands.
pub(in crate::view) fn summary_line(state: &RepoSearchState) -> String {
    let mut line = format!(
        "Commits: {} · Matching repositories: {}",
        state.hits.len(),
        state.matching_repositories()
    );
    if state.is_searching() {
        let left = state
            .targets
            .iter()
            .filter(|target| {
                target.status == gitcomet_state::repo_search::RepoSearchStatus::Searching
            })
            .count();
        line.push_str(&format!(" · Searching {left} more…"));
    }
    line
}

pub(in crate::view) const PARTIAL_RESULTS: &str = "Partial results. Narrow the search.";

#[cfg(test)]
mod tests {
    use super::{
        DAY, DateRange, RepoSearchState, Timezone, build_query, known_repositories, parse_day,
        summary_line,
    };
    use gitcomet_core::commit_search::CommitSearchHit;
    use gitcomet_core::domain::CommitId;
    use gitcomet_state::repo_search::{RepoSearchHit, RepoSearchStatus, RepoSearchTarget};
    use std::path::PathBuf;
    use std::sync::Arc;

    const NOON_2024_03_10: i64 = 1_710_072_000;

    #[test]
    fn ranges_start_at_local_midnight() {
        let utc = Timezone::Utc;
        let midnight = NOON_2024_03_10 - 12 * 3600;
        assert_eq!(
            DateRange::Today.bounds(NOON_2024_03_10, utc, "", ""),
            Ok((Some(midnight), None))
        );
        assert_eq!(
            DateRange::Last7Days.bounds(NOON_2024_03_10, utc, "", ""),
            Ok((Some(midnight - 6 * DAY), None))
        );
        assert_eq!(
            DateRange::Last30Days.bounds(NOON_2024_03_10, Timezone::Fixed(3600), "", ""),
            Ok((Some(midnight - 3600 - 29 * DAY), None))
        );
        assert_eq!(
            DateRange::AnyTime.bounds(NOON_2024_03_10, utc, "", ""),
            Ok((None, None))
        );
    }

    #[test]
    fn custom_dates_include_the_end_day_and_reject_bad_input() {
        let utc = Timezone::Utc;
        let start = parse_day("2024-03-01", utc).unwrap();
        assert_eq!(start, 1_709_251_200);
        assert_eq!(
            DateRange::Custom.bounds(0, utc, "2024-03-01", "2024-03-01"),
            Ok((Some(start), Some(start + DAY)))
        );
        assert_eq!(
            DateRange::Custom.bounds(0, utc, "", "2024-03-01"),
            Ok((None, Some(start + DAY)))
        );
        assert!(DateRange::Custom.bounds(0, utc, "2024-02-30", "").is_err());
        assert!(DateRange::Custom.bounds(0, utc, "March 1", "").is_err());
        assert!(DateRange::Custom.bounds(0, utc, "", "").is_err());
        assert_eq!(
            DateRange::Custom.bounds(0, utc, "2024-03-02", "2024-03-01"),
            Err("The end date is before the start date.")
        );
        assert_eq!(parse_day("2024-02-29", utc), Some(1_709_164_800));
    }

    #[test]
    fn queries_carry_the_range_and_reject_bad_terms() {
        let query = build_query(
            "fix",
            DateRange::Today,
            NOON_2024_03_10,
            Timezone::Utc,
            "",
            "",
        )
        .unwrap();
        assert_eq!(query.since, Some(NOON_2024_03_10 - 12 * 3600));
        assert!(build_query(" ", DateRange::AnyTime, 0, Timezone::Utc, "", "").is_err());
        assert!(build_query("a\nb", DateRange::AnyTime, 0, Timezone::Utc, "", "").is_err());
    }

    #[test]
    fn known_repositories_keep_order_without_repeats() {
        let a = PathBuf::from("/a");
        let b = PathBuf::from("/b");
        let c = PathBuf::from("/c");
        let known = known_repositories(
            [&a],
            [&b, &a],
            std::slice::from_ref(&c),
            std::slice::from_ref(&b),
        );
        assert_eq!(known, [a, b, c]);
    }

    #[test]
    fn the_summary_counts_commits_and_matching_repositories() {
        let hit = CommitSearchHit {
            id: CommitId("aa".into()),
            time: 1,
            author: String::new(),
            summary: String::new(),
            message: String::new(),
        };
        let mut state = RepoSearchState::default();
        state.targets = vec![
            RepoSearchTarget {
                path: PathBuf::from("/a"),
                status: RepoSearchStatus::Done { more: false },
                common_dir: None,
                hits: Arc::new(vec![hit.clone()]),
            },
            RepoSearchTarget {
                path: PathBuf::from("/b"),
                status: RepoSearchStatus::Searching,
                common_dir: None,
                hits: Arc::default(),
            },
        ];
        state.hits = Arc::new(vec![RepoSearchHit {
            repo: PathBuf::from("/a"),
            hit,
        }]);
        assert_eq!(
            summary_line(&state),
            "Commits: 1 · Matching repositories: 1 · Searching 1 more…"
        );
    }
}

/// Where Locate is headed, and whether Back returns to the results.
#[derive(Debug, Default)]
pub(in crate::view) struct SearchReturn {
    /// A located commit whose repository is still opening.
    pending: Option<(PathBuf, gitcomet_core::domain::CommitId)>,
    /// The last thing the user did was Locate: Back reopens the results.
    back_to_results: bool,
}

impl super::GitCometView {
    pub(crate) fn open_repo_search(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        use super::{PopoverKind, PopoverRequest};
        if self
            .popover_host
            .read(cx)
            .is_kind_open(&PopoverKind::RepoSearch)
        {
            return;
        }
        if self.command_palette_open {
            self.close_command_palette(window, cx);
        }
        if self.reveal_commit_open {
            self.close_reveal_commit(window, cx);
        }
        self.search_return.back_to_results = false;
        let request = PopoverRequest::from(PopoverKind::RepoSearch);
        let request = match window.focused(cx) {
            Some(focus) => request.returning_focus_to(focus),
            None => request,
        };
        self.open_popover_centered(request, window, cx);
    }

    /// Opens `repo`'s tab, or activates it, and reveals `commit` there once
    /// it has loaded.
    pub(in crate::view) fn locate_search_hit(
        &mut self,
        repo: PathBuf,
        commit: gitcomet_core::domain::CommitId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.search_return = SearchReturn {
            pending: Some((repo.clone(), commit)),
            back_to_results: true,
        };
        self.activate_or_open_repo_path(repo, cx);
        self.finish_pending_locate(cx);
    }

    /// Reveals a located commit once its repository is open and active.
    pub(in crate::view) fn finish_pending_locate(&mut self, cx: &mut gpui::Context<Self>) {
        let Some((path, _)) = &self.search_return.pending else {
            return;
        };
        let Some(repo) = self
            .state
            .repos
            .iter()
            .find(|repo| &repo.spec.workdir == path)
        else {
            return;
        };
        if !matches!(repo.open, gitcomet_state::model::Loadable::Ready(())) {
            if matches!(repo.open, gitcomet_state::model::Loadable::Error(_)) {
                self.search_return.pending = None;
            }
            return;
        }
        let repo_id = repo.id;
        if self.state.active_repo != Some(repo_id) {
            self.store
                .dispatch(gitcomet_state::msg::Msg::SetActiveRepo { repo_id });
            return;
        }
        if let Some((_, commit)) = self.search_return.pending.take() {
            self.reveal_commit_in_history(repo_id, commit, cx);
        }
    }

    /// Back right after Locate reopens the search results instead of
    /// stepping the timeline. True when it did.
    pub(in crate::view) fn back_to_search_results(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !std::mem::take(&mut self.search_return.back_to_results) {
            return false;
        }
        self.search_return.pending = None;
        self.open_repo_search(window, cx);
        true
    }
}

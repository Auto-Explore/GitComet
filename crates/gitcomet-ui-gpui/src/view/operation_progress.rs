//! The progress card for long git operations: fetch, pull, maintenance and
//! cleaning up branches.
use gitcomet_core::git_operation::GitOperationId;
use gitcomet_core::git_progress::{GitProgressMeter, parse_progress_detail};
use gitcomet_state::model::{GitHookOperation, GitHookOperationStatus, RepoId};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum OperationProgressDetail<'a> {
    Count(u64),
    Transfer {
        count: u64,
        total: u64,
        transferred: Option<&'a str>,
        throughput: Option<&'a str>,
    },
    /// Sizes already written out, as an extension's card reports them.
    Bytes {
        done: &'a str,
        total: &'a str,
        throughput: Option<&'a str>,
    },
    Raw(&'a str),
}

const SHOW_AFTER: Duration = Duration::from_secs(2);

/// Git recommends maintenance for a repository; its card asks the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MaintenanceRecommendation {
    pub(super) repo_id: RepoId,
    pub(super) repo_name: String,
}

/// What one progress card shows, whoever's work it is. `selector` and `id`
/// name its elements for tests.
pub(super) struct ProgressCardFace<'a> {
    pub(super) selector: &'static str,
    pub(super) spinner: &'static str,
    pub(super) id: u64,
    pub(super) title: gpui::SharedString,
    pub(super) subtitle: &'a str,
    pub(super) elapsed: String,
    pub(super) explanation: Option<&'static str>,
    pub(super) phase: &'a str,
    pub(super) percent: Option<u8>,
    pub(super) estimated: bool,
    pub(super) detail: Option<OperationProgressDetail<'a>>,
}

impl ProgressCardFace<'_> {
    /// `46%`, or `~46%` for a GitComet estimate.
    pub(super) fn percent_label(&self) -> Option<String> {
        let percent = self.percent?;
        Some(if self.estimated {
            format!("~{percent}%")
        } else {
            format!("{percent}%")
        })
    }
}

pub(super) const MAINTENANCE_RECOMMENDATION_TEXT: &str = "This repository would benefit from \
     maintenance. It repacks objects and indexes commits so Git and history stay fast; large \
     repositories can take several minutes.";

/// What the card shows of one running operation; compared on every state
/// apply, so it leaves out the operation's output buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OperationProgress {
    pub(super) repo_id: RepoId,
    pub(super) operation_id: GitOperationId,
    pub(super) label: String,
    /// Repository name and the operation's context, e.g. `app · All remotes`.
    pub(super) subtitle: String,
    pub(super) started: SystemTime,
    pub(super) cancelling: bool,
    pub(super) progress: Option<GitProgressMeter>,
    pub(super) command: Option<Arc<str>>,
    pub(super) latest_line: String,
}

impl OperationProgress {
    pub(super) fn from_operation(
        repo_id: RepoId,
        repo_name: &str,
        operation: &GitHookOperation,
    ) -> Self {
        let subtitle = match operation.context.as_deref() {
            Some(context) if !context.is_empty() => format!("{repo_name} · {context}"),
            _ => repo_name.to_string(),
        };
        Self {
            repo_id,
            operation_id: operation.id,
            label: operation.label.clone(),
            subtitle,
            started: operation.time,
            cancelling: operation.status == GitHookOperationStatus::Cancelling,
            progress: operation.active_hook_name().map_or_else(
                || operation.progress.clone(),
                |name| {
                    Some(GitProgressMeter {
                        title: Arc::from(format!("Running {name} hook")),
                        percent: None,
                        estimated: false,
                    })
                },
            ),
            command: operation.command.clone(),
            latest_line: operation.latest_line.clone(),
        }
    }

    pub(super) fn is_visible(&self, now: SystemTime) -> bool {
        self.label == "Pull"
            || self
                .progress
                .as_ref()
                .is_some_and(|progress| !progress.estimated)
            || now
                .duration_since(self.started)
                .is_ok_and(|elapsed| elapsed >= SHOW_AFTER)
    }

    pub(super) fn title(&self) -> String {
        if self.cancelling {
            return "Stopping…".to_string();
        }
        match self.label.as_str() {
            "Fetch" => "Fetching…".to_string(),
            "Pull" => "Pulling…".to_string(),
            "Clean up branches" => "Cleaning up branches…".to_string(),
            "Maintenance" => "Optimizing repository…".to_string(),
            label => format!("{label}…"),
        }
    }

    /// What the operation is for, where its title says too little.
    pub(super) fn explanation(&self) -> Option<&'static str> {
        (self.label == "Maintenance").then_some(
            "Git is repacking objects so it stays fast. Large repositories can take several \
             minutes.",
        )
    }

    pub(super) fn phase(&self) -> &str {
        self.progress
            .as_ref()
            .map_or("Starting…", |progress| &progress.title)
    }

    /// The card's face at `now`.
    pub(super) fn face(&self, now: SystemTime) -> ProgressCardFace<'_> {
        ProgressCardFace {
            selector: "operation_progress",
            spinner: "operation_progress_spinner",
            id: self.operation_id.0,
            title: self.title().into(),
            subtitle: &self.subtitle,
            elapsed: self.elapsed(now),
            explanation: self.explanation(),
            phase: self.phase(),
            percent: self.progress.as_ref().and_then(|meter| meter.percent),
            estimated: self.is_estimated(),
            detail: self.detail(),
        }
    }

    pub(super) fn is_estimated(&self) -> bool {
        self.progress
            .as_ref()
            .is_some_and(|progress| progress.estimated)
    }

    pub(super) fn detail(&self) -> Option<OperationProgressDetail<'_>> {
        if self.latest_line.is_empty() {
            return None;
        }
        Some(match parse_progress_detail(&self.latest_line) {
            Some(detail)
                if self.progress.as_ref().is_some_and(|meter| {
                    !meter.estimated && meter.title.as_ref() == detail.title
                }) =>
            {
                match detail.total {
                    Some(total) => OperationProgressDetail::Transfer {
                        count: detail.count,
                        total,
                        transferred: detail.transferred,
                        throughput: detail.throughput,
                    },
                    None => OperationProgressDetail::Count(detail.count),
                }
            }
            _ => OperationProgressDetail::Raw(&self.latest_line),
        })
    }

    pub(super) fn elapsed(&self, now: SystemTime) -> String {
        format_elapsed(now.duration_since(self.started).unwrap_or_default())
    }
}

pub(super) fn format_elapsed(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!("{}h {:02}m", seconds / 3600, (seconds % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn progress(label: &str, meter: Option<GitProgressMeter>) -> OperationProgress {
        OperationProgress {
            repo_id: RepoId(1),
            operation_id: GitOperationId(1),
            label: label.to_string(),
            subtitle: "app".to_string(),
            started: SystemTime::UNIX_EPOCH,
            cancelling: false,
            progress: meter,
            command: None,
            latest_line: String::new(),
        }
    }

    #[test]
    fn elapsed_reads_as_seconds_minutes_or_hours() {
        assert_eq!(format_elapsed(Duration::from_secs(7)), "7s");
        assert_eq!(format_elapsed(Duration::from_secs(133)), "2m 13s");
        assert_eq!(format_elapsed(Duration::from_secs(3840)), "1h 04m");
    }

    #[test]
    fn card_waits_for_a_meter_or_two_seconds() {
        let started = SystemTime::UNIX_EPOCH;
        let mut quiet = progress("Fetch", None);
        assert!(!quiet.is_visible(started + Duration::from_secs(1)));
        assert!(quiet.is_visible(started + SHOW_AFTER));
        quiet.progress = Some(GitProgressMeter {
            title: Arc::from("Receiving objects"),
            percent: Some(3),
            estimated: false,
        });
        assert!(quiet.is_visible(started));
    }

    #[test]
    fn silent_pull_shows_immediately_without_an_invented_percentage() {
        let pull = progress("Pull", None);
        assert!(pull.is_visible(SystemTime::UNIX_EPOCH));
        assert_eq!(pull.face(SystemTime::UNIX_EPOCH).percent_label(), None);
        assert_eq!(pull.elapsed(SystemTime::UNIX_EPOCH), "0s");
    }

    #[test]
    fn estimated_meter_waits_like_a_quiet_operation() {
        // Maintenance's poller reports at once; a run done within a second
        // shows no card, only its result.
        let started = SystemTime::UNIX_EPOCH;
        let maintenance = progress(
            "Maintenance",
            Some(GitProgressMeter::estimated("Writing new pack", 10)),
        );
        assert!(!maintenance.is_visible(started + Duration::from_secs(1)));
        assert!(maintenance.is_visible(started + SHOW_AFTER));
    }

    #[test]
    fn estimates_are_marked_and_titles_follow_the_operation() {
        let measured = progress("Fetch", Some(GitProgressMeter::estimated("Writing", 46)));
        assert_eq!(
            measured
                .face(SystemTime::UNIX_EPOCH)
                .percent_label()
                .as_deref(),
            Some("~46%")
        );
        assert_eq!(measured.title(), "Fetching…");
        assert_eq!(progress("Pull", None).phase(), "Starting…");
        assert_eq!(
            progress("Pull", None)
                .face(SystemTime::UNIX_EPOCH)
                .percent_label(),
            None
        );
        let mut stopping = progress("Pull", None);
        stopping.cancelling = true;
        assert_eq!(stopping.title(), "Stopping…");
    }

    #[test]
    fn detail_parses_git_progress_and_preserves_raw_lines() {
        let mut op = progress("Fetch", None);
        assert_eq!(op.detail(), None);

        op.latest_line =
            "Receiving objects: 90% (854840/947019), 1.13 GiB | 10.33 MiB/s".to_string();
        assert_eq!(
            op.detail(),
            Some(OperationProgressDetail::Raw(
                "Receiving objects: 90% (854840/947019), 1.13 GiB | 10.33 MiB/s"
            ))
        );

        op.progress = Some(GitProgressMeter {
            title: Arc::from("Receiving objects"),
            percent: Some(90),
            estimated: false,
        });
        assert_eq!(
            op.detail(),
            Some(OperationProgressDetail::Transfer {
                count: 854840,
                total: 947019,
                transferred: Some("1.13 GiB"),
                throughput: Some("10.33 MiB/s"),
            })
        );

        op.progress = Some(GitProgressMeter {
            title: Arc::from("Enumerating objects"),
            percent: None,
            estimated: false,
        });
        op.latest_line = "remote: Enumerating objects: 1200".to_string();
        assert_eq!(op.detail(), Some(OperationProgressDetail::Count(1200)));

        op.latest_line = "LFS download 2/4 files · 1 MB of 8 MB".to_string();
        assert_eq!(
            op.detail(),
            Some(OperationProgressDetail::Raw(
                "LFS download 2/4 files · 1 MB of 8 MB"
            ))
        );

        let mut hook = progress(
            "Pull",
            Some(GitProgressMeter {
                title: Arc::from("Running post-merge hook"),
                percent: None,
                estimated: false,
            }),
        );
        hook.latest_line = "remote: Enumerating objects: 1200, done.".to_string();
        assert_eq!(
            hook.detail(),
            Some(OperationProgressDetail::Raw(
                "remote: Enumerating objects: 1200, done."
            ))
        );

        let mut estimated = progress(
            "Maintenance",
            Some(GitProgressMeter::estimated(
                "Computing commit graph generation numbers",
                50,
            )),
        );
        estimated.latest_line =
            "Computing commit graph generation numbers:  50% (100/200)".to_string();
        assert_eq!(
            estimated.detail(),
            Some(OperationProgressDetail::Raw(
                "Computing commit graph generation numbers:  50% (100/200)"
            ))
        );
    }
}

//! Limit status parallelism separately from the processes a worker may keep
//! alive. A worker can cache several long-running filter commands, plus a
//! single short-lived clean command. Reserve those slots together on its
//! first actual use of a filter. A walk that never filters a file never waits.
use crate::util::process_budget::{ProcessBudget, ProcessPriority};
use gitcomet_core::services::{CancellationToken, Result};
use gix::filter::plumbing::{Driver, Pipeline};
use std::num::NonZeroUsize;

const FILTER_PROCESS_LIMIT: usize = 16;
static FILTER_PROCESSES: ProcessBudget = ProcessBudget::new(FILTER_PROCESS_LIMIT, 0);

/// gix keys persistent clients by command, not by driver name. One-shot
/// programs share a slot since a worker finishes each before starting another.
fn processes_per_worker(drivers: &[Driver]) -> usize {
    let mut persistent = rustc_hash::FxHashSet::default();
    let mut one_shot = false;
    for driver in drivers {
        if let Some(command) = driver.process.as_ref().filter(|cmd| !cmd.is_empty()) {
            persistent.insert(command);
        } else if driver.clean.as_ref().is_some_and(|cmd| !cmd.is_empty()) {
            one_shot = true;
        }
    }
    persistent.len() + usize::from(one_shot)
}

pub(super) fn limit_processes(
    budget: &'static ProcessBudget,
    pipeline: &mut Pipeline,
    cancellation: &CancellationToken,
) -> usize {
    let wanted = processes_per_worker(&pipeline.options_mut().drivers);
    let Some(slots) = NonZeroUsize::new(wanted.min(budget.limit(ProcessPriority::Background)))
    else {
        return 0;
    };
    let token = cancellation.clone();
    pipeline
        .driver_state_mut()
        .set_process_limit(slots, move || {
            budget
                .acquire_until(ProcessPriority::Background, slots.get(), None, || {
                    token.is_cancelled()
                })
                .map(|permit| permit.expect("no deadline"))
                .map_err(std::io::Error::other)
        });
    slots.get()
}

pub(super) fn for_index(
    repo: &gix::Repository,
    index: &gix::index::State,
    pipeline: &mut Pipeline,
    cancellation: &CancellationToken,
) -> Result<Option<usize>> {
    cancellation.check_cancelled()?;
    let slots = limit_processes(&FILTER_PROCESSES, pipeline, cancellation);
    #[cfg(windows)]
    if let Some(limit) = benchmark_override() {
        return Ok(limit);
    }
    if slots == 0 {
        return Ok(None);
    }
    #[cfg(windows)]
    let wanted = production_limit(repo, index, cancellation, &pipeline.options_mut().drivers)?;
    #[cfg(not(windows))]
    let wanted = {
        let _ = (repo, index);
        Some(bounded_limit())
    };
    // Leave room for another walk where possible. Starting eight workers
    // with two drivers each would otherwise occupy the whole budget.
    let workers = (FILTER_PROCESS_LIMIT / 2 / slots).max(1);
    Ok(wanted.map(|threads| threads.min(workers)))
}

fn bounded_limit() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(8)
}

#[cfg(any(windows, test))]
fn production_limit(
    repo: &gix::Repository,
    index: &gix::index::State,
    cancellation: &CancellationToken,
    drivers: &[Driver],
) -> Result<Option<usize>> {
    use gix::index::entry::Mode;
    if processes_per_worker(drivers) == 0 {
        return Ok(None);
    }
    cancellation.check_cancelled()?;
    let Some(workdir) = repo.workdir() else {
        return Ok(None);
    };
    let regular =
        |entry: &&gix::index::Entry| matches!(entry.mode, Mode::FILE | Mode::FILE_EXECUTABLE);
    let files = index.entries().iter().filter(regular).count();
    let Ok(mut attributes) = repo.attributes_only(
        index,
        gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping,
    ) else {
        return Ok(Some(bounded_limit()));
    };
    // Only the effective filter controls this policy. Let gix stop matching
    // once it resolves that attribute, including through macros and overrides.
    let mut outcome = attributes.selected_attribute_matches(["filter"]);
    let mut filtered = 0usize;
    let mut bytes = 0u64;
    for entry in index.entries().iter().filter(regular) {
        cancellation.check_cancelled()?;
        let path = entry.path(index);
        let Ok(platform) = attributes.at_entry(path, Some(entry.mode)) else {
            return Ok(Some(bounded_limit()));
        };
        platform.matching_attributes(&mut outcome);
        let Some(name) = outcome.iter_selected().find_map(|matched| {
            let gix::attrs::StateRef::Value(value) = matched.assignment.state else {
                return None;
            };
            Some(value.as_bstr())
        }) else {
            continue;
        };
        if !drivers.iter().any(|driver| {
            driver.name == name
                && (driver.process.as_ref().is_some_and(|cmd| !cmd.is_empty())
                    || driver.clean.as_ref().is_some_and(|cmd| !cmd.is_empty()))
        }) {
            continue;
        }
        if name != super::super::large_files::LFS_FILTER_DRIVER {
            return Ok(Some(bounded_limit()));
        }
        filtered += 1;
        // Large and mixed worktrees keep enough parallelism for ordinary files.
        if files > 128 {
            return Ok(Some(bounded_limit()));
        }
        let Ok(path) = gix::path::from_bstr(path) else {
            return Ok(Some(bounded_limit()));
        };
        let Ok(metadata) = std::fs::symlink_metadata(workdir.join(path)) else {
            return Ok(Some(bounded_limit()));
        };
        bytes = bytes.saturating_add(metadata.len());
        if bytes > 64 * 1024 * 1024 {
            return Ok(Some(bounded_limit()));
        }
    }
    Ok(if filtered == 0 {
        None
    } else if filtered * 2 >= files {
        Some(1)
    } else {
        Some(bounded_limit())
    })
}

/// `Some(None)` explicitly requests the uncapped baseline. Normal builds never
/// consult the environment; absent/"production" selects the production policy.
#[cfg(windows)]
fn benchmark_override() -> Option<Option<usize>> {
    #[cfg(feature = "benchmarks")]
    if let Ok(value) = std::env::var("GITCOMET_BENCH_STATUS_WORKERS") {
        return match value.as_str() {
            "auto" => Some(None),
            "1" => Some(Some(1)),
            "4" | "8" => {
                Some(Some(value.parse::<usize>().unwrap().min(
                    std::thread::available_parallelism().map_or(1, usize::from),
                )))
            }
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{git_success, open_gix};

    /// Stages `path` with the configured LFS filter disabled, so git-lfs need
    /// not be installed. Index refreshes re-filter racily clean entries too.
    fn add_without_lfs(workdir: &std::path::Path, path: &str) {
        git_success(
            workdir,
            &[
                "-c",
                "filter.lfs.required=false",
                "-c",
                "filter.lfs.process=",
                "-c",
                "filter.lfs.clean=",
                "add",
                path,
            ],
        );
    }

    fn fixture(attributes: &str) -> (tempfile::TempDir, gix::Repository) {
        let dir = tempfile::tempdir().unwrap();
        git_success(dir.path(), &["init"]);
        std::fs::write(dir.path().join("a.bin"), b"asset").unwrap();
        std::fs::write(dir.path().join(".gitattributes"), attributes).unwrap();
        add_without_lfs(dir.path(), ".");
        git_success(
            dir.path(),
            &["config", "filter.lfs.process", "git-lfs filter-process"],
        );
        let repo = open_gix(dir.path());
        (dir, repo)
    }

    fn policy(repo: &gix::Repository) -> Option<usize> {
        production_limit(
            repo,
            &repo.index_or_empty().unwrap(),
            &CancellationToken::new(),
            &gix::filter::Pipeline::options(repo).unwrap().drivers,
        )
        .unwrap()
    }

    #[test]
    fn counts_distinct_processes_and_one_shared_clean_slot() {
        let dir = tempfile::tempdir().unwrap();
        git_success(dir.path(), &["init"]);
        let slots = || {
            let repo = open_gix(dir.path());
            processes_per_worker(&gix::filter::Pipeline::options(&repo).unwrap().drivers)
        };
        assert_eq!(slots(), 0);
        git_success(dir.path(), &["config", "filter.crypt.smudge", "cat"]);
        git_success(dir.path(), &["config", "filter.crypt.clean", ""]);
        assert_eq!(slots(), 0);
        git_success(dir.path(), &["config", "filter.crypt.clean", "cat"]);
        git_success(dir.path(), &["config", "filter.other.clean", "other"]);
        assert_eq!(slots(), 1);
        git_success(dir.path(), &["config", "filter.crypt.process", "first"]);
        git_success(dir.path(), &["config", "filter.share.process", "first"]);
        assert_eq!(slots(), 2);
        git_success(
            dir.path(),
            &["config", "filter.lfs.process", "git-lfs filter-process"],
        );
        assert_eq!(slots(), 3);
    }

    #[test]
    fn windows_limits_custom_drivers_with_or_without_lfs() {
        let (dir, _) = fixture("*.bin filter=demo\n");
        git_success(dir.path(), &["config", "filter.demo.clean", "cat"]);
        assert_eq!(policy(&open_gix(dir.path())), Some(bounded_limit()));
        git_success(dir.path(), &["config", "--unset", "filter.lfs.process"]);
        git_success(dir.path(), &["config", "--unset", "filter.demo.clean"]);
        git_success(
            dir.path(),
            &["config", "filter.demo.process", "demo-filter"],
        );
        assert_eq!(policy(&open_gix(dir.path())), Some(bounded_limit()));
    }

    #[test]
    fn configured_filter_without_matching_paths_keeps_parallelism() {
        let (_dir, repo) = fixture("*.unused filter=lfs\n");
        assert_eq!(policy(&repo), None);
    }

    #[test]
    fn resolves_effective_attributes_and_index_fallback() {
        let (dir, repo) =
            fixture("[attr]asset filter=lfs -diff -text\n*.bin asset\n*.bin eol=lf\n");
        assert_eq!(policy(&repo), Some(1));
        for assignment in ["-filter", "!filter", "filter", "filter=other"] {
            std::fs::write(
                dir.path().join(".git/info/attributes"),
                format!("a.bin {assignment} text eol=lf\n"),
            )
            .unwrap();
            assert_eq!(policy(&repo), None, "override: {assignment}");
        }
        std::fs::remove_file(dir.path().join(".git/info/attributes")).unwrap();
        std::fs::remove_file(dir.path().join(".gitattributes")).unwrap();
        assert_eq!(policy(&repo), Some(1));
    }

    #[test]
    fn selection_discovers_nested_filter_and_preserves_worktree_over_index_precedence() {
        let (dir, _) = fixture("* text=auto\n");
        let root = dir.path();
        std::fs::create_dir(root.join("nested")).unwrap();
        std::fs::write(root.join("nested/b.bin"), "asset").unwrap();
        git_success(root, &["add", "nested/b.bin"]);
        let repo = open_gix(root);
        assert_eq!(policy(&repo), None);

        // The selection is created before at_entry discovers this first
        // definition of filter. Unrelated later rules must not hide its value.
        let nested_attributes = root.join("nested/.gitattributes");
        std::fs::write(
            &nested_attributes,
            "*.bin filter=lfs\n*.bin text eol=lf -diff\n",
        )
        .unwrap();
        assert_eq!(policy(&repo), Some(bounded_limit()));

        add_without_lfs(root, "nested/.gitattributes");
        let repo = open_gix(root);
        std::fs::remove_file(&nested_attributes).unwrap();
        assert_eq!(policy(&repo), Some(bounded_limit()));
        std::fs::write(&nested_attributes, "*.bin !filter\n").unwrap();
        assert_eq!(policy(&repo), None);
        std::fs::remove_file(&nested_attributes).unwrap();
        assert_eq!(policy(&repo), Some(bounded_limit()));
    }

    #[test]
    fn global_attributes_and_nested_overrides_control_the_worker_policy() {
        let (dir, _) = fixture("");
        let global = dir.path().join(".git/global-attributes");
        std::fs::write(&global, "*.bin filter=lfs\n").unwrap();
        git_success(
            dir.path(),
            &["config", "core.attributesFile", global.to_str().unwrap()],
        );
        let repo = open_gix(dir.path());
        assert_eq!(policy(&repo), Some(1));
        std::fs::create_dir(dir.path().join("nested")).unwrap();
        std::fs::write(dir.path().join("nested/b.bin"), "asset").unwrap();
        add_without_lfs(dir.path(), "nested/b.bin");
        let repo = open_gix(dir.path());
        assert_eq!(policy(&repo), Some(1));
        std::fs::write(dir.path().join("nested/.gitattributes"), "*.bin -filter\n").unwrap();
        assert_eq!(policy(&repo), Some(bounded_limit()));
        std::fs::write(dir.path().join(".git/info/attributes"), "*.bin -filter\n").unwrap();
        assert_eq!(policy(&repo), None);
    }

    #[test]
    fn large_assets_keep_bounded_parallelism_and_classification_is_cancellable() {
        let (dir, repo) = fixture("*.bin filter=lfs\n");
        std::fs::OpenOptions::new()
            .write(true)
            .open(dir.path().join("a.bin"))
            .unwrap()
            .set_len(65 * 1024 * 1024)
            .unwrap();
        assert_eq!(policy(&repo), Some(bounded_limit()));
        let token = CancellationToken::new();
        token.cancel();
        assert!(
            production_limit(
                &repo,
                &repo.index_or_empty().unwrap(),
                &token,
                &gix::filter::Pipeline::options(&repo).unwrap().drivers
            )
            .is_err()
        );
    }

    /// `GITCOMET_PROBE_REPO=<worktree> cargo test -p gitcomet-git-gix --lib
    /// timing_worker_limit -- --ignored --nocapture`: the Windows status
    /// policy's cost per refresh where `filter.lfs` is configured globally.
    #[test]
    #[ignore = "timing probe"]
    fn timing_worker_limit_policy() {
        let root = std::path::PathBuf::from(
            std::env::var_os("GITCOMET_PROBE_REPO").expect("set GITCOMET_PROBE_REPO"),
        );
        let repo = open_gix(&root);
        let index = repo.index_or_empty().unwrap();
        let mut samples = Vec::new();
        let mut limit = None;
        for _ in 0..5 {
            let started = std::time::Instant::now();
            limit = production_limit(
                &repo,
                &index,
                &CancellationToken::new(),
                &gix::filter::Pipeline::options(&repo).unwrap().drivers,
            )
            .unwrap();
            samples.push(started.elapsed());
        }
        samples.sort();
        println!(
            "timing worker_limit entries {} limit {limit:?} p50 {:?}",
            index.entries().len(),
            samples[2]
        );
    }
}

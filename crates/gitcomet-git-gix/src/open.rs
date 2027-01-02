use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::path_utils::git_dir_for_workdir;
use std::path::Path;

/// [`open_worktree_repo_with`] with gix's default permissions.
pub(crate) fn open_worktree_repo(workdir: &Path) -> gix::Result<gix::Repository> {
    open_worktree_repo_with(workdir, gix::open::Permissions::default())
}

/// Open the repository backing the worktree at `workdir`, reading config,
/// environment and attribute files only from the sources `permissions` allow.
///
/// This is the single point in the crate that turns a worktree path into an
/// open [`gix::Repository`]. It routes through [`git_dir_for_workdir`] so that a
/// worktree whose directory ends in `.git` (e.g. `/path/myrepo.git`) is opened
/// via its inner `.git` entry rather than being misread by gix as a bare git
/// directory.
///
/// gix 0.85 offers no open-option to force this: when a path ends in `.git` it
/// sets `looks_like_git_dir` and refuses to append `.git`, and `open_path_as_is`
/// only governs the opposite branch. Resolving the path ourselves is therefore
/// the intended fix — so keep every worktree open going through here.
///
/// The raw [`gix::Error`] is returned so callers can map it to their own
/// error type or treat "not a repository" as absence.
pub(crate) fn open_worktree_repo_with(
    workdir: &Path,
    permissions: gix::open::Permissions,
) -> gix::Result<gix::Repository> {
    open_worktree_repo_with_options(
        workdir,
        gix::open::Options::default().permissions(permissions),
    )
}

/// As [`open_worktree_repo_with`], with caller-selected opening options.
/// Path handling and conditional include reloads remain shared by every opener.
pub(crate) fn open_worktree_repo_with_options(
    workdir: &Path,
    options: gix::open::Options,
) -> gix::Result<gix::Repository> {
    let options = allow_linux_names_in_wsl(options, workdir);
    let mut repo = gix::open_opts(git_dir_for_workdir(workdir), options)?;
    crate::refs::reload_conditional_includes(&mut repo)?;
    configure_repository_reads(&mut repo, workdir)?;
    Ok(repo)
}

/// The override that lets gix read Linux file names in a WSL repository.
const LINUX_NAMES: &str = "gitoxide.core.protectWindows=false";

/// A repository inside a WSL distribution holds Linux file names that
/// Windows forbids, such as `a:b.txt` or `notes.`. Git in the distribution
/// writes those files; gix only reads the repository, and its Windows name
/// checks would refuse trees Git accepts (building an index from `HEAD` for
/// unstage, for example). The NTFS checks stay on, as they are in Git. Set at
/// open: gix reads this check's setting once, so a later config edit is not
/// seen. No caller sets other CLI overrides, which this replaces.
fn allow_linux_names_in_wsl(options: gix::open::Options, workdir: &Path) -> gix::open::Options {
    if gitcomet_core::wsl::wsl_location(workdir).is_none() {
        return options;
    }
    options.cli_overrides([LINUX_NAMES])
}

fn configure_repository_reads(repo: &mut gix::Repository, workdir: &Path) -> gix::Result<()> {
    let wsl = repo.git_dir_trust() == gix::sec::Trust::Reduced
        && gitcomet_core::wsl::wsl_location(workdir).is_some();
    let mut config = repo.config_snapshot_mut();
    if wsl {
        expose_wsl_remotes(&mut config);
    }
    // Git verifies the index checksum only during fsck. Hashing it at every
    // read costs twice as much as decoding it. We never write it through gix.
    config
        .set_raw_value(gix::config::tree::Index::SKIP_HASH, "true")
        .map_err(gix::Error::from_error)?;
    config.commit()?;
    Ok(())
}

/// Windows cannot establish the Linux owner's identity through the share.
/// gix then hides the remotes needed to map refs to branches. Limit the
/// exception to direct repository remote sections, excluding included files.
fn expose_wsl_remotes(config: &mut gix::config::File) {
    let ids: Vec<_> = config
        .sections_by_name("remote")
        .into_iter()
        .flatten()
        .filter(|section| {
            let meta = section.meta();
            meta.level == 0
                && meta.source.kind() == gix::config::source::Kind::Repository
                && section.header().subsection_name().is_some()
        })
        .map(|section| section.id())
        .collect();
    for id in ids {
        if let Some(mut section) = config.section_mut_by_id(id) {
            section.set_trust(gix::sec::Trust::Full);
        }
    }
}

/// Translate a failed [`open_worktree_repo_with`] into the crate's error type.
///
/// The operation and path remain diagnostic facts; "not a repository" and I/O
/// retain their existing classifications. Callers that treat a missing
/// repository as absence check [`gix::Error::is_not_found`] themselves instead.
pub(crate) fn map_open_error(error: gix::Error, context: &str, path: &Path) -> Error {
    // gix's std::error::Error source skips its root diagnostic. Inspect its
    // typed tree before erasing it, and preserve the OS cause for recovery.
    if let Some(exhausted) = error.iter_errors().find_map(|cause| {
        let code = cause.downcast_ref::<std::io::Error>()?.raw_os_error()?;
        let mapped = Error::from(std::io::Error::from_raw_os_error(code));
        mapped.is_file_descriptor_exhaustion().then_some(mapped)
    }) {
        return exhausted.with_context(format!("{context}: {error}"), Some(path));
    }
    // gix classifies "not a git repository" (and a missing path) as not-found.
    if error.is_not_found() {
        return Error::new(ErrorKind::NotARepository)
            .with_source(error)
            .with_context(context, Some(path));
    }
    let io_kind = error.iter_errors().find_map(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind)
    });
    let kind = match io_kind {
        Some(kind) => ErrorKind::Io(kind),
        None => ErrorKind::Backend(format!("{error:#}")),
    };
    Error::new(kind)
        .with_source(error)
        .with_context(context, Some(path))
}

#[cfg(test)]
mod tests {
    #[test]
    fn wsl_reads_remote_metadata_without_trusting_the_repository() {
        use crate::test_support::{git_success, init_test_repo};
        use gix::sec::Trust;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        init_test_repo(root);
        git_success(
            root,
            &["remote", "add", "origin", "https://example.invalid/git"],
        );
        let options = gix::open::Options::default().with_enforced_trust(Trust::Reduced);
        let mut repo = gix::open_opts(root, options).unwrap();
        super::configure_repository_reads(&mut repo, root).unwrap();
        assert!(repo.remote_names().is_empty());
        super::configure_repository_reads(
            &mut repo,
            std::path::Path::new(r"\\wsl.localhost\Ubuntu\home\repo"),
        )
        .unwrap();
        assert!(repo.find_remote("origin").is_ok());
        assert_eq!(repo.git_dir_trust(), Trust::Reduced);
        assert!(
            repo.config_snapshot()
                .plumbing()
                .sections_by_name("core")
                .unwrap()
                .any(|s| {
                    s.meta().source == gix::config::Source::Local
                        && s.meta().trust == Trust::Reduced
                })
        );
    }

    #[test]
    fn a_wsl_repository_reads_linux_names_that_windows_forbids() {
        use std::io::Write as _;
        use std::process::Stdio;
        let dir = tempfile::tempdir().unwrap();
        let git = |args: &[&str], input: &str| -> String {
            let mut command = gitcomet_core::test_support::git_fixture::git_command();
            gitcomet_core::test_support::git_fixture::apply_isolated_git_config_env(&mut command);
            let mut child = command
                .args(args)
                .current_dir(dir.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(output.status.success(), "git {args:?}");
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        git(&["init", "-q"], "");
        let blob = git(&["hash-object", "-w", "--stdin"], "a\n");
        let tree = git(&["mktree"], &format!("100644 blob {blob}\ta:b.txt\n"));
        let tree = gix::ObjectId::from_hex(tree.as_bytes()).unwrap();
        let open = |workdir: &std::path::Path| {
            let options = super::allow_linux_names_in_wsl(gix::open::Options::isolated(), workdir);
            gix::open_opts(dir.path().join(".git"), options).unwrap()
        };
        let share = std::path::Path::new(r"\\wsl.localhost\Ubuntu\home\me\repo");
        assert!(open(share).index_from_tree(&tree).is_ok());
        // Elsewhere gix keeps its defaults: Windows names refused on Windows.
        assert_eq!(
            open(dir.path()).index_from_tree(&tree).is_ok(),
            !cfg!(windows)
        );
    }

    #[cfg(unix)]
    #[test]
    fn descriptor_exhaustion_at_the_gix_root_remains_classifiable() {
        for code in [rustix::io::Errno::MFILE, rustix::io::Errno::NFILE] {
            let error =
                gix::Error::from_error(std::io::Error::from_raw_os_error(code.raw_os_error()));
            let mapped = super::map_open_error(error, "gix open", std::path::Path::new("repo"));
            assert!(mapped.is_file_descriptor_exhaustion());
            assert!(!matches!(
                mapped.kind(),
                gitcomet_core::error::ErrorKind::NotARepository
            ));
            assert_eq!(
                mapped.context().unwrap().path(),
                Some(std::path::Path::new("repo"))
            );
        }
    }

    #[test]
    fn open_error_preserves_io_kinds_without_semantic_classifications() {
        for kind in [std::io::ErrorKind::Other, std::io::ErrorKind::InvalidData] {
            let error = gix::Error::from_error(std::io::Error::new(kind, "repository read failed"));
            let path = std::path::Path::new("repository");
            let mapped = super::map_open_error(error, "gix open", path);
            assert!(
                matches!(mapped.kind(), gitcomet_core::error::ErrorKind::Io(actual) if *actual == kind)
            );
            let source = std::error::Error::source(&mapped)
                .expect("repository open errors retain their cause");
            let source = source.downcast_ref::<gix::Error>().unwrap();
            let io = source
                .iter_errors()
                .find_map(|cause| cause.downcast_ref::<std::io::Error>())
                .unwrap();
            assert_eq!(io.to_string(), "repository read failed");
            assert_eq!(mapped.context().unwrap().operation(), "gix open");
            assert_eq!(mapped.context().unwrap().path(), Some(path));
        }
    }

    #[test]
    fn open_error_displays_io_cause_beneath_repository_configuration_context() {
        use gix::error::{ErrorExt, message};

        let io = std::io::Error::from_raw_os_error(13);
        let kind = io.kind();
        let io_message = io.to_string();
        let error = io.and_raise(message("Repository configuration could not be loaded"));
        let mapped = super::map_open_error(error, "gix open", std::path::Path::new("repository"));

        assert!(
            matches!(mapped.kind(), gitcomet_core::error::ErrorKind::Io(actual) if *actual == kind)
        );
        let source = std::error::Error::source(&mapped)
            .unwrap()
            .downcast_ref::<gix::Error>()
            .unwrap();
        assert!(source.iter_errors().any(|cause| {
            cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.raw_os_error() == Some(13))
        }));
        let rendered = mapped.to_string();
        assert!(rendered.contains("gix open (repository)"), "{rendered}");
        assert!(
            rendered.contains("Repository configuration could not be loaded"),
            "{rendered}"
        );
        assert!(rendered.contains(&io_message), "{rendered}");
    }

    #[test]
    fn open_error_names_the_innermost_cause() {
        let dir = tempfile::tempdir().unwrap();
        let git = crate::util::git_workdir_cmd_for(dir.path())
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(git.success());
        let config = dir.path().join(".git/config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text = text.replace("repositoryformatversion = 0", "repositoryformatversion = 1");
        text.push_str("[extensions]\n\tobjectFormat = sha512\n");
        std::fs::write(&config, text).unwrap();

        let error = super::open_worktree_repo(dir.path()).unwrap_err();
        let message = super::map_open_error(error, "gix open", dir.path()).to_string();
        assert!(message.contains("objectFormat"), "{message}");
        assert!(message.contains("sha512"), "{message}");
    }
}

//! Worktree reads can start filters without going through a Git command.
use gix::filter::plumbing::{Pipeline, pipeline::convert::ToGitOutcome};
use gix::objs::Find as _;
use std::io::Read;
use std::path::Path;

/// Amend only the commands gix has selected after applying config trust
/// and precedence. The repository and any concurrent writes are unaffected.
pub(super) fn guard(pipeline: &mut Pipeline) {
    for driver in &mut pipeline.options_mut().drivers {
        for command in [&mut driver.clean, &mut driver.process]
            .into_iter()
            .flatten()
        {
            if !command.is_empty() {
                *command = crate::util::guard_read_filter(command).into();
            }
        }
    }
}

/// gix exposes the driver options on the inner pipeline. Keep its original
/// attribute stack for both the path lookup and the conversion.
pub(super) struct ReadFilters<'repo> {
    inner: Pipeline,
    repo: &'repo gix::Repository,
    pub(super) attributes: gix::AttributeStack<'repo>,
}

impl<'repo> ReadFilters<'repo> {
    pub(super) fn new(pipeline: gix::filter::Pipeline<'repo>) -> Self {
        let repo = pipeline.repo();
        let (mut inner, stack) = pipeline.into_parts();
        guard(&mut inner);
        Self {
            inner,
            repo,
            attributes: gix::AttributeStack::new(stack, repo),
        }
    }

    pub(super) fn cleans(&mut self, name: &gix::bstr::BStr) -> bool {
        self.inner.options_mut().drivers.iter().any(|driver| {
            driver.name == name && (driver.clean.is_some() || driver.process.is_some())
        })
    }

    pub(super) fn convert_to_git<R: Read>(
        &mut self,
        source: R,
        path: &Path,
        index: &gix::index::State,
    ) -> gix::Result<ToGitOutcome<'_, R>> {
        let attributes = self.attributes.at_path(path, None)?;
        // Automatic line-ending conversion may need the original index blob.
        let mut index_blob = |buf: &mut Vec<u8>| {
            let key = gix::path::to_unix_separators_on_windows(gix::path::into_bstr(path)?);
            let Some(entry) = index.entry_by_path(key.as_ref()) else {
                return Ok(None);
            };
            let object = self.repo.objects.try_find(&entry.id, buf)?;
            Ok(object
                .is_some_and(|o| o.kind == gix::objs::Kind::Blob)
                .then_some(()))
        };
        self.inner.convert_to_git(
            source,
            path,
            &mut |_, selected| {
                attributes.matching_attributes(selected);
            },
            &mut index_blob,
        )
    }
}

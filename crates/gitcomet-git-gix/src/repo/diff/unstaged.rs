use super::{
    CancellationToken, Diff, DiffArea, DiffTarget, Error, GixRepo, Path,
    run_git_parsed_stdout_cancellable,
};
use crate::repo::text_attributes::resolve_text_attributes_on;

impl GixRepo {
    pub(in crate::repo) fn unstaged_patches_impl(
        &self,
        paths: &[&Path],
        cancellation: &CancellationToken,
    ) -> Option<Vec<Diff>> {
        let (first, rest) = paths.split_first()?;
        cancellation.check_cancelled().ok()?;
        let repo = self.repo_with_current_config().ok()?;
        let index = repo.index_or_empty().ok()?;
        let mut attributes = self.attribute_index.stack(&repo, &index).ok()?;
        let mut headers = Vec::with_capacity(paths.len());
        for (ix, &path) in paths.iter().enumerate() {
            cancellation.check_cancelled().ok()?;
            if path.is_absolute()
                || paths[..ix]
                    .iter()
                    .any(|other| other.starts_with(path) || path.starts_with(other))
                || resolve_text_attributes_on(&repo, &mut attributes, path)
                    .encoding
                    .is_some_and(|attr| attr.encoding.is_some())
            {
                return None;
            }
            let name = path.to_str()?;
            #[cfg(windows)]
            let name = name.replace('\\', "/");
            if name.contains(['"', '\\']) || name.chars().any(char::is_control) {
                return None;
            }
            headers.push(format!("diff --git a/{name} b/{name}"));
        }
        let target = DiffTarget::working_tree(first.to_path_buf(), DiffArea::Unstaged);
        let mut command = self.build_unified_diff_command(&target);
        command.args(rest);
        let (text, notice) =
            run_git_parsed_stdout_cancellable(command, "git diff", false, cancellation, |stdout| {
                Diff::read_unified_text(stdout).map_err(Error::from)
            })
            .ok()?;
        if notice.is_some() || cancellation.is_cancelled() {
            return None;
        }
        let sections = split_patches(&text, &headers)?;
        paths
            .iter()
            .zip(sections)
            .map(|(path, patch)| {
                cancellation.check_cancelled().ok()?;
                let target = DiffTarget::working_tree(path.to_path_buf(), DiffArea::Unstaged);
                Some(Diff::from_unified(target, patch.unwrap_or_default()))
            })
            .collect()
    }
}

fn split_patches<'a>(text: &'a str, headers: &[String]) -> Option<Vec<Option<&'a str>>> {
    let mut result = vec![None; headers.len()];
    let mut start = 0;
    for end in text
        .match_indices("\ndiff ")
        .map(|(ix, _)| ix + 1)
        .chain([text.len()])
    {
        if start == end {
            continue;
        }
        let patch = &text[start..end];
        let heading = patch.lines().next()?;
        let ix = headers.iter().position(|expected| expected == heading)?;
        if result[ix].replace(patch).is_some() {
            return None;
        }
        start = end;
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::split_patches;

    #[test]
    fn ambiguous_output_requires_separate_reads() {
        let headers = ["diff --git a/x b/x".to_string()];
        for output in [
            "diff --git a/x b/y\n",
            "diff --git a/x b/x\ndiff --git a/x b/x\n",
            "diff --git a/x b/x\ndiff --cc y\n",
            "diff --git \"a/x\" \"b/x\"\n",
            "unknown\ndiff --git a/x b/x\n",
        ] {
            assert!(split_patches(output, &headers).is_none());
        }
    }
}

use crate::refs::failure;
use crate::repo::status::is_plain_directory;
use gitcomet_core::services::Result;
use std::fs;

pub(super) fn check_registrations(repo: &gix::Repository) -> Result<()> {
    let dir = repo.common_dir().join("worktrees");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let private = entry?.path();
        if !is_plain_directory(&private)
            || !fs::symlink_metadata(private.join("gitdir")).is_ok_and(|link| link.is_file())
            || !fs::symlink_metadata(private.join("HEAD")).is_ok_and(|head| head.is_file())
        {
            return Err(failure(format!(
                "Cannot verify the worktree registration at {}. Repair it before cleanup.",
                private.display()
            )));
        }
    }
    Ok(())
}

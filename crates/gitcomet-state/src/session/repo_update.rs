//! Persist the tab selection and its recent-list changes in a single transaction.
use super::repos::{apply_recent_promotion, apply_recent_removal};
use super::{SessionReposSnapshot, SessionUpdate, UiSessionFile, update_session_file};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecentRepoChange {
    Promote(PathBuf),
    Remove(PathBuf),
}

pub(crate) struct RepoUpdate {
    pub tabs: SessionReposSnapshot,
    pub recent: Vec<RecentRepoChange>,
}

impl RepoUpdate {
    pub(crate) fn persist(&self, path: &Path) -> io::Result<()> {
        update_session_file(path, |file| {
            for change in &self.recent {
                match change {
                    RecentRepoChange::Promote(path) => apply_recent_promotion(file, path),
                    RecentRepoChange::Remove(path) => apply_recent_removal(file, path),
                };
            }
            apply_tabs(file, &self.tabs)
        })
    }
}

pub(super) fn apply_tabs(
    file: &mut UiSessionFile,
    snapshot: &SessionReposSnapshot,
) -> SessionUpdate {
    file.open_repos = snapshot
        .open_repos
        .iter()
        .map(|path| path.to_string())
        .collect();
    file.active_repo = snapshot
        .active_repo_index
        .and_then(|ix| snapshot.open_repos.get(ix))
        .map(|path| path.to_string());

    SessionUpdate::Write
}

#[cfg(test)]
mod tests {
    use super::{
        RecentRepoChange::{Promote, Remove},
        RepoUpdate, SessionReposSnapshot,
    };
    use crate::session::{
        extension_namespace_from_path, load_from_path, path_storage_key,
        persist_extension_namespace_to_path,
    };
    use std::{fs, path::Path};

    fn tabs(one: &Path) -> SessionReposSnapshot {
        SessionReposSnapshot {
            open_repos: vec![path_storage_key(one).into()].into(),
            active_repo_index: Some(0),
        }
    }

    #[test]
    fn tab_batch_backs_up_unreadable_data_and_preserves_extension_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&path, "{unreadable").unwrap();
        RepoUpdate {
            tabs: tabs(&a),
            recent: vec![Promote(b.clone())],
        }
        .persist(&path)
        .unwrap();
        let backup = dir.path().join("session.json.unreadable.bak");
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{unreadable");
        let data = serde_json::json!({"state": [11, "example"]});
        persist_extension_namespace_to_path("example", Some(data.clone()), &path).unwrap();
        RepoUpdate {
            tabs: tabs(&b),
            recent: vec![Promote(a.clone()), Remove(b.clone()), Promote(a.clone())],
        }
        .persist(&path)
        .unwrap();
        let saved = load_from_path(&path);
        assert_eq!(saved.active_repo, Some(b.clone()));
        assert_eq!(saved.open_repos, [b]);
        assert_eq!(saved.recent_repos, [a]);
        assert_eq!(extension_namespace_from_path("example", &path), Some(data));
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{unreadable");
    }

    #[cfg(unix)]
    #[test]
    fn batch_round_trips_native_paths_and_removes_aliases() {
        use std::{
            ffi::OsStr,
            os::unix::{ffi::OsStrExt, fs::symlink},
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // APFS rejects invalid UTF-8 filenames. A missing repository must
        // still round-trip, independently of the live symlink below.
        let native = root.join(OsStr::from_bytes(b"repo-\xff"));
        let folder = root.join("repo");
        fs::create_dir(&folder).unwrap();
        let alias = root.join("alias");
        symlink(&folder, &alias).unwrap();
        let path = root.join("session.json");
        RepoUpdate {
            tabs: tabs(&native),
            recent: vec![
                Promote(native.clone()),
                Promote(folder.clone()),
                Promote(alias.clone()),
            ],
        }
        .persist(&path)
        .unwrap();
        let saved = load_from_path(&path);
        assert_eq!(saved.active_repo.as_ref(), Some(&native));
        assert_eq!(saved.recent_repos, [folder, native.clone()]);
        RepoUpdate {
            tabs: tabs(&native),
            recent: vec![Remove(alias)],
        }
        .persist(&path)
        .unwrap();
        assert_eq!(load_from_path(&path).recent_repos, [native]);
    }
}

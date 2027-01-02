use gitcomet_state::session::{self, NamedLayouts, UiSettings, Workspace};
use gitcomet_state::store::{AppStore, UiSettingsWrites};
use std::io;
use std::path::{Path, PathBuf};

fn live() -> bool {
    crate::ui_runtime::current().persists_session()
}

fn when_live(write: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    if live() { write() } else { Ok(()) }
}

#[derive(Default)]
pub(crate) struct WindowSettings(UiSettingsWrites);
gitcomet_ui_kit::global_state!(WindowSettings);

impl WindowSettings {
    pub(crate) fn enqueue(&mut self, settings: UiSettings) {
        if live() {
            self.0.enqueue(settings);
        }
    }
}

#[derive(Default)]
pub(crate) struct SettingsDraft {
    writer: gitcomet_state::store::UiSettingsDraft,
    revision: u64,
}

impl SettingsDraft {
    pub(crate) fn enqueue(
        &mut self,
        settings: UiSettings,
    ) -> Option<smol::channel::Receiver<io::Result<()>>> {
        self.revision = self.revision.wrapping_add(1);
        if live() {
            self.writer.enqueue(settings)
        } else {
            None
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
}

pub(crate) fn load_for_window(cx: &gpui::App) -> session::UiSession {
    cx.try_read_global::<WindowSettings>()
        .map_or_else(session::load, |writes| writes.0.load())
}

pub(crate) fn persist_ui_settings(settings: UiSettings) -> io::Result<()> {
    when_live(|| session::persist_ui_settings(settings))
}

pub(crate) fn persist_font_fallback_families(families: Vec<String>) -> io::Result<()> {
    when_live(|| session::persist_font_fallback_families(families))
}

pub(crate) fn persist_mergetool_window_size(width: u32, height: u32) -> io::Result<()> {
    when_live(|| session::persist_mergetool_window_size(width, height))
}

pub(crate) fn persist_workspaces(workspaces: &[Workspace]) -> io::Result<()> {
    when_live(|| session::persist_workspaces(workspaces))
}

/// Changes the saved layouts on disk and returns them. `None` when no file
/// backs them.
pub(crate) fn update_named_layouts<R>(
    change: impl FnOnce(&mut NamedLayouts) -> R,
) -> Option<io::Result<(NamedLayouts, R)>> {
    if live() {
        session::update_named_layouts(change)
    } else {
        None
    }
}

pub(crate) fn persist_pinned_repo(workdir: &Path) -> io::Result<()> {
    when_live(|| session::persist_pinned_repo(workdir))
}

pub(crate) fn remove_pinned_repo(workdir: &Path) -> io::Result<()> {
    when_live(|| session::remove_pinned_repo(workdir))
}

pub(crate) fn remove_recent_repo(store: &AppStore, workdir: &Path) {
    if live() {
        store.forget_recent_repo(workdir);
    }
}

pub(crate) fn enqueue_recent_document(path: PathBuf, remove: bool) {
    if live() {
        session::enqueue_recent_document(path, remove);
    }
}

pub(crate) fn persist_survey_prompt_opened(survey_id: &str) -> io::Result<()> {
    when_live(|| session::persist_survey_prompt_opened(survey_id))
}

pub(crate) fn persist_survey_prompt_postponed(
    survey_id: &str,
    postpone_seconds: u64,
) -> io::Result<()> {
    when_live(|| session::persist_survey_prompt_postponed(survey_id, postpone_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_runtime::{UiRuntime, with_override};
    use std::path::PathBuf;

    const SESSION_FILE_ENV: &str = "GITCOMET_SESSION_FILE";
    const SUBTEST_ENV: &str = "GITCOMET_SESSION_WRITES_SUBTEST";
    const RECENT_REPO: &str = "/tmp/gitcomet-recent-repo";
    const UNPINNED_REPO: &str = "/tmp/gitcomet-unpinned-repo";
    const PINNED_REPO: &str = "/tmp/gitcomet-pinned-repo";

    fn write_everything(store: &AppStore) {
        let _ = SettingsDraft::default().enqueue(UiSettings {
            external_merge_command: Some(Some("merge".into())),
            ..UiSettings::default()
        });
        WindowSettings::default().enqueue(UiSettings {
            diff_word_wrap: Some(true),
            ..UiSettings::default()
        });
        persist_ui_settings(UiSettings {
            italic_comments: Some(true),
            ..UiSettings::default()
        })
        .unwrap();
        persist_font_fallback_families(vec!["Fallback Sans".to_string()]).unwrap();
        persist_mergetool_window_size(900, 700).unwrap();
        persist_workspaces(&[]).unwrap();
        update_named_layouts(|layouts| layouts.hint_seen = true)
            .transpose()
            .unwrap();
        remove_recent_repo(store, Path::new(RECENT_REPO));
        remove_pinned_repo(Path::new(UNPINNED_REPO)).unwrap();
        persist_pinned_repo(Path::new(PINNED_REPO)).unwrap();
        persist_survey_prompt_opened("survey").unwrap();
        persist_survey_prompt_postponed("survey", 60).unwrap();
    }

    const WRITER_PREFIXES: [&str; 5] = ["persist_", "remove_", "enqueue_", "claim_", "update_"];
    const EXPLICIT_PATH_SUFFIXES: [&str; 3] = ["_to_path", "_from_path", "_at"];

    fn writes_the_default_session(name: &str) -> bool {
        WRITER_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
            && !EXPLICIT_PATH_SUFFIXES
                .iter()
                .any(|suffix| name.ends_with(suffix))
    }

    fn identifier(text: &str) -> &str {
        let end = text
            .find(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .unwrap_or(text.len());
        &text[..end]
    }

    fn session_paths(source: &str) -> Vec<String> {
        let mut names = Vec::new();
        for (at, _) in source.match_indices("session::") {
            let rest = &source[at + "session::".len()..];
            match rest.strip_prefix('{') {
                Some(group) => {
                    let group = &group[..group.find('}').unwrap_or(group.len())];
                    names.extend(
                        group
                            .split(',')
                            .map(|item| identifier(item.trim()).to_string()),
                    );
                }
                None => names.push(identifier(rest).to_string()),
            }
        }
        names
    }

    #[test]
    fn the_guard_sees_calls_and_brace_imports_of_default_path_writers() {
        let names = session_paths(
            "session::remove_recent_repo(p); use gitcomet_state::session::{self, enqueue_recent_document, UiSettings};\nsession::persist_ui_settings_to_path(s, p);",
        );
        let writers: Vec<_> = names
            .iter()
            .filter(|name| writes_the_default_session(name))
            .collect();
        assert_eq!(writers, ["remove_recent_repo", "enqueue_recent_document"]);
    }

    #[test]
    fn every_session_write_goes_through_this_module() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut sources = Vec::new();
        gitcomet_ui_kit::test_support::rust_sources_under(&src, &mut sources);
        let offenders: Vec<String> = sources
            .iter()
            .filter(|path| !path.ends_with("session_writes.rs"))
            .flat_map(|path| {
                let source = std::fs::read_to_string(path).unwrap();
                let production =
                    gitcomet_ui_kit::test_support::source_guards::production_text(&source)
                        .to_string();
                let relative = path.strip_prefix(&src).unwrap().display().to_string();
                session_paths(&production)
                    .into_iter()
                    .filter(|name| writes_the_default_session(name))
                    .map(|name| format!("{relative}: {name}"))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert!(
            offenders.is_empty(),
            "these write the session file directly; use crate::session_writes: {offenders:?}"
        );
    }

    #[test]
    fn session_writes_reach_the_file_only_in_a_live_runtime() {
        let directory = tempfile::tempdir().unwrap();
        let session_file = directory.path().join("session.json");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("session_writes::tests::session_writes_in_a_subprocess")
            .arg("--exact")
            .arg("--nocapture")
            .env(SESSION_FILE_ENV, &session_file)
            .env(SUBTEST_ENV, "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "subtest failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "the subtest must run"
        );
    }

    #[test]
    fn session_writes_in_a_subprocess() {
        if std::env::var_os(SUBTEST_ENV).is_none() {
            return;
        }
        let session_file = PathBuf::from(std::env::var_os(SESSION_FILE_ENV).unwrap());
        session::persist_recent_repo_to_path(Path::new(RECENT_REPO), &session_file).unwrap();
        session::persist_pinned_repo_to_path(Path::new(UNPINNED_REPO), &session_file).unwrap();
        let seeded = std::fs::read(&session_file).unwrap();

        let (store, _events) =
            AppStore::new_test(std::sync::Arc::new(crate::view::test_support::TestBackend));
        write_everything(&store);
        AppStore::flush_session_updates();
        assert_eq!(
            std::fs::read(&session_file).unwrap(),
            seeded,
            "a test runtime must not write the session file"
        );
        assert!(!session::load_named_layouts().hint_seen);

        with_override(UiRuntime::live(), || write_everything(&store));
        AppStore::flush_session_updates();
        let loaded = session::load_from_path(&session_file);
        assert_eq!(loaded.external_merge_command.as_deref(), Some("merge"));
        assert_eq!(loaded.diff_word_wrap, Some(true));
        assert_eq!(loaded.italic_comments, Some(true));
        assert_eq!(loaded.font_fallback_families, vec!["Fallback Sans"]);
        assert_eq!(loaded.mergetool_window_width, Some(900));
        assert!(session::load_named_layouts().hint_seen);
        assert_eq!(loaded.pinned_repos, vec![PathBuf::from(PINNED_REPO)]);
        assert!(loaded.recent_repos.is_empty());
    }
}

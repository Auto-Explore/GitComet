//! The blame of what the sides bring to the open conflict.

use super::super::super::conflict_load::{conflict_file_loaded, load_conflict_file};
use super::super::{blame_loaded, load_blame};
use super::{backend_error, clock, new_state_with_repo, repo_mut};
use crate::model::{AppState, ConflictFile, ConflictFileLoadMode, Loadable, RepoId};
use crate::msg::Effect;
use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
use gitcomet_core::domain::{BlameSource, FileConflictKind};
use gitcomet_core::services::ConflictSide::{self, Ours, Theirs};
use gitcomet_core::services::{BlameLine, Result};
use std::path::PathBuf;

const REPO: RepoId = RepoId(1);

fn blame_of(commit: &str) -> Vec<BlameLine> {
    vec![BlameLine {
        commit_id: commit.into(),
        author: "Ada".into(),
        author_time_unix: None,
        summary: "a change".into(),
        body: None,
        line: "text".into(),
        prior_exists: false,
        source_path: None,
        prior_commit: None,
    }]
}

struct Conflicted(AppState);

impl Conflicted {
    fn new() -> Self {
        Self(new_state_with_repo(REPO))
    }

    /// Read the conflict of a file, for the first time or again.
    fn read(&mut self, path: &str, ours: &str, theirs: &str) {
        let effects =
            load_conflict_file(&mut self.0, REPO, path.into(), ConflictFileLoadMode::Full);
        let [Effect::LoadConflictFile { request, .. }] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        let text = |text: &str| ConflictPayload::Text(text.into());
        let kind = FileConflictKind::BothModified;
        let session = ConflictSession::from_stage_inputs(
            path.into(),
            kind,
            text("base\n"),
            text(ours),
            text(theirs),
        );
        let file = ConflictFile::empty(PathBuf::from(path));
        let read = Ok(Some(file));
        conflict_file_loaded(
            &clock(),
            &mut self.0,
            REPO,
            *request,
            path.into(),
            read,
            Some(session.into()),
        );
    }

    /// Ask for the blame of a side. Returns whether it is loaded now.
    fn ask(&mut self, path: &str, side: ConflictSide) -> bool {
        let source = BlameSource::ConflictSide(side);
        let effects = load_blame(&mut self.0, REPO, path.into(), source.clone());
        let is_wanted = |effect: &Effect| {
            matches!(effect, Effect::LoadBlame { repo_id: REPO, path: own, source: of }
                if own.as_os_str() == path && *of == source)
        };
        assert!(effects.iter().all(is_wanted), "{effects:?}");
        assert!(effects.len() < 2, "{effects:?}");
        !effects.is_empty()
    }

    fn loaded(&mut self, path: &str, side: ConflictSide, result: Result<Vec<BlameLine>>) {
        let source = BlameSource::ConflictSide(side);
        blame_loaded(&clock(), &mut self.0, REPO, path.into(), source, result);
    }

    fn rev(&mut self) -> u64 {
        repo_mut(&mut self.0, REPO).conflict_state.blame.rev()
    }

    /// What is known about both sides.
    fn shown(&mut self) -> [String; 2] {
        let blame = &repo_mut(&mut self.0, REPO).conflict_state.blame;
        [Ours, Theirs].map(|side| match blame.lines(side) {
            Loadable::NotLoaded => "-".into(),
            Loadable::Loading => "loading".into(),
            Loadable::Ready(lines) => lines.iter().map(|line| &*line.commit_id).collect(),
            Loadable::Error(error) => error.clone(),
        })
    }
}

#[test]
fn each_side_of_the_open_conflict_is_blamed_once() {
    let mut conflict = Conflicted::new();
    assert!(!conflict.ask("a.txt", Ours), "no conflict is open");
    conflict.read("a.txt", "ours\n", "theirs\n");
    assert!(!conflict.ask("b.txt", Ours), "another file is open");
    assert_eq!(conflict.shown(), ["-", "-"]);

    assert!(conflict.ask("a.txt", Ours));
    assert!(!conflict.ask("a.txt", Ours), "it is on its way");
    assert_eq!(conflict.shown(), ["loading", "-"]);
    assert!(conflict.ask("a.txt", Theirs));
    let before = conflict.rev();
    conflict.loaded("b.txt", Ours, Ok(blame_of("other")));
    assert_eq!(conflict.shown(), ["loading", "loading"]);
    assert_eq!(conflict.rev(), before);
    conflict.loaded("a.txt", Ours, Ok(blame_of("one")));
    assert_eq!(conflict.shown(), ["one", "loading"]);
    assert_ne!(conflict.rev(), before);
    conflict.loaded("a.txt", Theirs, Err(backend_error("no such commit")));
    let [ours, theirs] = conflict.shown();
    assert_eq!(ours, "one");
    assert!(theirs.contains("no such commit"), "{theirs}");

    // Neither the diff nor a side that is done takes another one.
    conflict.loaded("a.txt", Ours, Ok(blame_of("late")));
    assert_eq!(conflict.shown()[0], "one");
    let diff = &repo_mut(&mut conflict.0, REPO).diff_state;
    assert!(matches!(diff.blame, Loadable::NotLoaded));
    assert_eq!(diff.blame_source, None);
}

#[test]
fn a_side_keeps_its_blame_as_long_as_its_text() {
    let mut conflict = Conflicted::new();
    let blamed = |conflict: &mut Conflicted, path: &str| {
        for (side, commit) in [(Ours, "one"), (Theirs, "two")] {
            assert!(conflict.ask(path, side));
            conflict.loaded(path, side, Ok(blame_of(commit)));
        }
        assert_eq!(conflict.shown(), ["one", "two"]);
    };
    conflict.read("a.txt", "ours\n", "theirs\n");
    blamed(&mut conflict, "a.txt");
    let before = conflict.rev();
    conflict.read("a.txt", "ours\n", "theirs\n");
    assert_eq!(conflict.shown(), ["one", "two"]);
    assert_eq!(conflict.rev(), before);
    conflict.read("a.txt", "ours\n", "theirs again\n");
    assert_eq!(conflict.shown(), ["one", "-"]);
    assert_ne!(conflict.rev(), before);
    conflict.read("a.txt", "ours again\n", "theirs again\n");
    assert_eq!(conflict.shown(), ["-", "-"]);

    blamed(&mut conflict, "a.txt");
    let before = conflict.rev();
    conflict.read("b.txt", "ours again\n", "theirs again\n");
    assert_eq!(conflict.shown(), ["-", "-"], "another file");
    assert_ne!(conflict.rev(), before);
}

#[test]
fn a_blame_of_an_earlier_text_is_not_shown() {
    let mut conflict = Conflicted::new();
    conflict.read("a.txt", "ours\n", "theirs\n");
    assert!(conflict.ask("a.txt", Ours));
    conflict.read("a.txt", "ours again\n", "theirs\n");
    assert_eq!(conflict.shown(), ["loading", "-"]);
    assert!(!conflict.ask("a.txt", Ours), "one is on its way");
    conflict.loaded("a.txt", Ours, Ok(blame_of("one")));
    assert_eq!(conflict.shown(), ["-", "-"]);
    assert!(conflict.ask("a.txt", Ours));
    conflict.loaded("a.txt", Ours, Ok(blame_of("two")));
    assert_eq!(conflict.shown(), ["two", "-"]);
}

use super::*;
use gitcomet_extension_api::ExtensionId;
use gitcomet_state::model::{NavStack, RepoId};

const A: RepoKey = (RepoId(1), 1);
const B: RepoKey = (RepoId(2), 1);

/// Ids of a history's entries, oldest first.
fn history_ids<const N: usize>() -> [NavEntryId; N] {
    let mut stack = NavStack::<usize>::default();
    std::array::from_fn(|entry| {
        stack.record(entry);
        stack.current_id().expect("a recorded entry has an id")
    })
}

fn contribution(local: &'static str) -> ContributionId {
    ExtensionId::new("com.example.visits")
        .unwrap()
        .contribution(local)
        .unwrap()
}

fn keep(
    data: &mut HistoryVisitData,
    repo: RepoKey,
    entry: Option<NavEntryId>,
    local: &'static str,
    value: &'static str,
) {
    data.keep(repo, entry, contribution(local), Rc::new(value));
}

/// What each contribution kept with `entry`, by local id.
fn kept(
    data: &HistoryVisitData,
    repo: RepoKey,
    entry: Option<NavEntryId>,
) -> Vec<(String, &'static str)> {
    let mut kept: Vec<_> = data
        .kept(repo, entry)
        .into_iter()
        .map(|(contribution, value)| {
            (
                contribution.to_string(),
                *value.downcast_ref::<&str>().expect("a test value"),
            )
        })
        .collect();
    kept.sort();
    kept
}

fn lens(value: &'static str) -> (String, &'static str) {
    (contribution("lens").to_string(), value)
}

fn notes(value: &'static str) -> (String, &'static str) {
    (contribution("notes").to_string(), value)
}

#[test]
fn test_a_later_update_replaces_what_the_contribution_kept() {
    let [entry] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, Some(entry), "lens", "first");
    keep(&mut data, A, Some(entry), "notes", "kept");
    keep(&mut data, A, Some(entry), "lens", "second");
    assert_eq!(kept(&data, A, Some(entry)), [lens("second"), notes("kept")]);
}

#[test]
fn test_data_follows_its_step_to_the_entry_that_replaced_it() {
    let [step, rewrite] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, Some(step), "lens", "step");
    data.follow(A, |id| {
        if id == step {
            EntryFate::Replaced(rewrite)
        } else {
            EntryFate::Held
        }
    });
    assert_eq!(kept(&data, A, Some(step)), []);
    assert_eq!(kept(&data, A, Some(rewrite)), [lens("step")]);
}

#[test]
fn test_the_replacing_entry_keeps_data_kept_with_it_and_the_newest_of_the_rest_moves() {
    let [older, newer, rewrite] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, Some(newer), "lens", "newer");
    keep(&mut data, A, Some(older), "lens", "older");
    keep(&mut data, A, Some(older), "notes", "older");
    keep(&mut data, A, Some(rewrite), "notes", "rewrite");
    data.follow(A, |id| {
        if id == rewrite {
            EntryFate::Held
        } else {
            EntryFate::Replaced(rewrite)
        }
    });
    assert_eq!(
        kept(&data, A, Some(rewrite)),
        [lens("newer"), notes("rewrite")]
    );
    assert_eq!(kept(&data, A, Some(older)), []);
    assert_eq!(kept(&data, A, Some(newer)), []);
}

#[test]
fn test_data_goes_with_a_dropped_entry_and_stays_with_a_held_or_newer_one() {
    let [dropped, held, newer] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, Some(dropped), "lens", "dropped");
    keep(&mut data, A, Some(held), "lens", "held");
    keep(&mut data, A, Some(newer), "lens", "newer");
    keep(&mut data, A, None, "lens", "root");
    data.follow(A, |id| {
        if id == dropped {
            EntryFate::Dropped
        } else if id == held {
            EntryFate::Held
        } else {
            EntryFate::Unissued
        }
    });
    assert_eq!(kept(&data, A, Some(dropped)), []);
    assert_eq!(kept(&data, A, Some(held)), [lens("held")]);
    assert_eq!(kept(&data, A, Some(newer)), [lens("newer")]);
    assert_eq!(kept(&data, A, None), [lens("root")]);
}

#[test]
fn test_following_one_repository_leaves_another_alone() {
    let [entry, rewrite] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, B, Some(entry), "lens", "other");
    data.follow(A, |_| EntryFate::Dropped);
    data.follow(A, |_| EntryFate::Replaced(rewrite));
    assert_eq!(kept(&data, B, Some(entry)), [lens("other")]);
}

#[test]
fn test_data_kept_with_the_unrecorded_root_moves_to_its_recorded_id() {
    let [root, other] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, None, "lens", "unrecorded");
    keep(&mut data, A, None, "notes", "unrecorded");
    keep(&mut data, A, Some(root), "notes", "recorded");
    keep(&mut data, B, None, "lens", "other repository");
    data.bind_root(A, root);
    assert_eq!(
        kept(&data, A, Some(root)),
        [lens("unrecorded"), notes("recorded")]
    );
    assert_eq!(kept(&data, A, None), []);
    assert_eq!(kept(&data, A, Some(other)), []);
    assert_eq!(kept(&data, B, None), [lens("other repository")]);
}

#[test]
fn test_closing_a_repository_drops_its_data() {
    let [entry] = history_ids();
    let mut data = HistoryVisitData::default();
    keep(&mut data, A, Some(entry), "lens", "closed");
    keep(&mut data, A, None, "notes", "closed");
    keep(&mut data, B, Some(entry), "lens", "open");
    data.retain_repos(|repo| repo == B);
    assert_eq!(kept(&data, A, Some(entry)), []);
    assert_eq!(kept(&data, A, None), []);
    assert_eq!(kept(&data, B, Some(entry)), [lens("open")]);
}

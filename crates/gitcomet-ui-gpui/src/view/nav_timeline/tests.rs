use super::*;
use ViewNavDir::{Back, Forward};
use gitcomet_state::model::{NavStack, RepoId};

const A: RepoKey = (RepoId(1), 1);
const B: RepoKey = (RepoId(2), 1);

/// Ids of a history's entries, oldest first.
fn history_ids(count: usize) -> Vec<NavEntryId> {
    let mut stack = NavStack::<usize>::default();
    (0..count)
        .map(|entry| {
            stack.record(entry);
            stack.current_id().expect("a recorded entry has an id")
        })
        .collect()
}

fn history(repo: RepoKey, id: NavEntryId) -> Entry {
    Entry {
        repo,
        destination: Destination::History(Some(id)),
    }
}

fn unrecorded_history(repo: RepoKey) -> Entry {
    Entry {
        repo,
        destination: Destination::History(None),
    }
}

fn view_id(local: &'static str) -> ContributionId {
    gitcomet_extension_api::ExtensionId::new("com.example.timeline")
        .unwrap()
        .contribution(local)
        .unwrap()
}

fn view(repo: RepoKey, local: &'static str) -> Entry {
    Entry {
        repo,
        destination: Destination::View {
            id: view_id(local),
            place: None,
        },
    }
}

fn view_at(repo: RepoKey, local: &'static str, key: impl Into<SharedString>) -> Entry {
    let key = key.into();
    with_place(repo, local, Place::new(key.clone(), key))
}

fn with_place(repo: RepoKey, local: &'static str, place: Place) -> Entry {
    Entry {
        repo,
        destination: Destination::View {
            id: view_id(local),
            place: Some(place),
        },
    }
}

/// Every entry opens, as itself.
fn as_recorded(entry: &Entry) -> Option<Opens> {
    Some(match &entry.destination {
        Destination::History(id) => Opens::History {
            repo: entry.repo,
            entry: *id,
            working_tree_root: id.is_none(),
        },
        Destination::View { id, place } => Opens::View {
            repo: entry.repo,
            id: id.clone(),
            place: place.as_ref().map(|place| place.key.clone()),
        },
    })
}

fn visits_in(steps: impl Iterator<Item = (VisitId, Opens)>) -> Vec<VisitId> {
    steps.map(|(visit, _)| visit).collect()
}

fn steps(timeline: &NavTimeline, dir: ViewNavDir) -> Vec<VisitId> {
    visits_in(timeline.steps(dir, as_recorded))
}

fn visited<const N: usize>(entries: [Entry; N]) -> (NavTimeline, [VisitId; N]) {
    let mut timeline = NavTimeline::default();
    let visits = entries.map(|entry| {
        timeline.record(entry);
        timeline.current_id().unwrap()
    });
    (timeline, visits)
}

fn step(timeline: &mut NavTimeline, dir: ViewNavDir) -> Pending {
    let (visit, _) = timeline.steps(dir, as_recorded).next().unwrap();
    timeline.prepare_existing(visit, Some(dir)).unwrap()
}

fn commit_visit(timeline: &mut NavTimeline, visit: VisitId) {
    let pending = timeline.prepare_existing(visit, None).unwrap();
    assert_eq!(timeline.accept(pending.request), Some(pending));
}

#[test]
fn test_repeated_back_uses_pending_candidate_and_commits_only_the_latest_reply() {
    let (mut timeline, [first, middle, last]) =
        visited([view(A, "one"), view(A, "two"), view(A, "three")]);
    let older = step(&mut timeline, Back);
    let newer = step(&mut timeline, Back);
    assert_eq!(older.target, Some(middle));
    assert_eq!(newer.target, Some(first));
    assert!(newer.request > older.request);
    assert_eq!(timeline.current_id(), Some(last));
    assert_eq!(timeline.current(), Some(&view(A, "three")));
    timeline.acknowledge(Some(newer.request));
    assert_eq!(timeline.accept(older.request), None);
    assert_eq!(timeline.decline(older.request), None);
    assert_eq!(timeline.pending(), Some(&newer));
    assert_eq!(timeline.accept(newer.request), Some(newer.clone()));
    assert_eq!(timeline.current(), Some(&newer.entry));
    assert_eq!(steps(&timeline, Forward), [middle, last]);
    assert_eq!(timeline.accept(newer.request), None);
}

#[test]
fn test_reversing_back_to_the_committed_visit_cancels_without_another_request() {
    let (mut timeline, [older, current]) = visited([view(A, "one"), view(A, "two")]);
    let back = step(&mut timeline, Back);
    assert_eq!(timeline.prepare_existing(older, None), None);
    assert_eq!(timeline.pending().unwrap().request, back.request);
    assert_eq!(timeline.pending().unwrap().direction, None);
    assert_eq!(steps(&timeline, Forward), [current]);
    assert_eq!(timeline.prepare_existing(current, Some(Forward)), None);
    assert_eq!(timeline.pending(), None);
    assert_eq!(timeline.accept(back.request), None);
    assert_eq!(steps(&timeline, Back), [older]);
    assert!(steps(&timeline, Forward).is_empty());
}

#[test]
fn test_new_candidate_only_branches_when_accepted() {
    let (mut timeline, [origin, ahead]) = visited([view(A, "one"), view(A, "ahead")]);
    commit_visit(&mut timeline, origin);
    let next = view_at(B, "review", "pull/1");
    let cancelled = timeline.prepare_new(next.clone());
    assert_eq!((cancelled.target, cancelled.direction), (None, None));
    assert_eq!(steps(&timeline, Back), [origin]);
    assert!(steps(&timeline, Forward).is_empty());
    assert!(timeline.entry(ahead).is_some());
    assert_eq!(timeline.cancel_pending(), Some(cancelled.clone()));
    assert_eq!(timeline.decline(cancelled.request), None);
    let refused = timeline.prepare_new(next.clone());
    assert_eq!(timeline.decline(refused.request), Some(refused));
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(steps(&timeline, Forward), [ahead]);
    let same = timeline.prepare_new(view(A, "one"));
    assert_eq!(steps(&timeline, Forward), [ahead]);
    timeline.accept(same.request).unwrap();
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(steps(&timeline, Forward), [ahead]);

    let accepted = timeline.prepare_new(next.clone());
    timeline.accept(accepted.request).unwrap();
    assert_eq!(timeline.current(), Some(&next));
    assert!(timeline.current_id().unwrap() > ahead);
    assert_eq!(timeline.entry(ahead), None);
    assert_eq!(steps(&timeline, Back), [origin]);
}

#[test]
fn test_empty_timeline_can_prepare_a_first_visit_or_lose_its_repository() {
    let mut timeline = NavTimeline::default();
    let old = timeline.prepare_new(view(A, "one"));
    assert_eq!(timeline.current_id(), None);
    for dir in [Back, Forward] {
        assert!(steps(&timeline, dir).is_empty());
    }
    timeline.retain_repos(|repo| repo != A);
    assert_eq!(timeline.accept(old.request), None);
    let first = timeline.prepare_new(view(B, "two"));
    timeline.accept(first.request).unwrap();
    assert_eq!(timeline.current(), Some(&view(B, "two")));
    assert!(steps(&timeline, Back).is_empty());
}

#[test]
fn test_binding_the_initial_history_updates_saved_visits_and_an_existing_request_in_place() {
    let ids = history_ids(2);
    let reopened = (A.0, A.1 + 1);
    let (mut timeline, [first, other, exact, other_lifetime, current]) = visited([
        unrecorded_history(A),
        unrecorded_history(B),
        history(A, ids[1]),
        unrecorded_history(reopened),
        unrecorded_history(A),
    ]);
    let pending = timeline.prepare_existing(first, Some(Back)).unwrap();
    timeline.bind_initial_history(A, ids[0]);
    timeline.bind_initial_history(A, ids[1]);
    assert_eq!(timeline.current_id(), Some(current));
    assert_eq!(timeline.entry(first), Some(&history(A, ids[0])));
    assert_eq!(timeline.entry(current), Some(&history(A, ids[0])));
    assert_eq!(timeline.entry(exact), Some(&history(A, ids[1])));
    assert_eq!(timeline.entry(other), Some(&unrecorded_history(B)));
    assert_eq!(
        timeline.entry(other_lifetime),
        Some(&unrecorded_history(reopened))
    );
    let accepted = timeline.accept(pending.request).unwrap();
    assert_eq!(accepted.target, Some(first));
    assert_eq!(accepted.direction, Some(Back));
    assert_eq!(accepted.entry, history(A, ids[0]));
    assert_eq!(timeline.current_id(), Some(first));
    assert_eq!(
        steps(&timeline, Forward),
        [other, exact, other_lifetime, current]
    );
}

#[test]
fn test_visits_naming_a_step_rewritten_in_place_follow_it_and_can_be_tried_again() {
    let ids = history_ids(3);
    let (root, replaced, rewrite) = (ids[0], ids[1], ids[2]);
    let (mut timeline, [elsewhere, start, rewritten, _]) = visited([
        history(B, replaced),
        history(A, root),
        history(A, replaced),
        view(A, "one"),
    ]);
    let declined = timeline.prepare_existing(rewritten, Some(Back)).unwrap();
    timeline.decline(declined.request);
    assert_eq!(steps(&timeline, Back), [start, elsewhere]);

    timeline.follow_replacements(A, |id| (id == replaced).then_some(rewrite));
    assert_eq!(timeline.entry(rewritten), Some(&history(A, rewrite)));
    assert_eq!(timeline.entry(start), Some(&history(A, root)));
    assert_eq!(timeline.entry(elsewhere), Some(&history(B, replaced)));
    assert_eq!(steps(&timeline, Back), [rewritten, start, elsewhere]);
}

#[test]
fn test_a_request_for_a_step_rewritten_in_place_lands_on_the_rewrite() {
    let ids = history_ids(3);
    let (root, replaced, rewrite) = (ids[0], ids[1], ids[2]);
    let (mut timeline, [_, target, _]) =
        visited([history(A, root), history(A, replaced), view(A, "one")]);
    let pending = step(&mut timeline, Back);
    assert_eq!(pending.target, Some(target));

    timeline.follow_replacements(A, |id| (id == replaced).then_some(rewrite));
    let pending = timeline.pending().cloned().unwrap();
    assert_eq!(pending.entry, history(A, rewrite));
    let accepted = timeline.accept(pending.request).unwrap();
    assert_eq!(accepted.entry, history(A, rewrite));
    assert_eq!(timeline.current_id(), Some(target));
}

#[test]
fn test_binding_a_new_history_request_makes_its_recorded_root_exact_after_eviction() {
    let ids = history_ids(2);
    let live_history = |entry: &Entry| match entry.destination {
        Destination::History(_) => Some(Opens::History {
            repo: entry.repo,
            entry: Some(ids[1]),
            working_tree_root: false,
        }),
        _ => as_recorded(entry),
    };
    let (mut timeline, [initial, origin]) = visited([unrecorded_history(A), view(B, "origin")]);
    assert_eq!(
        timeline.steps(Back, live_history).next(),
        Some((
            initial,
            Opens::History {
                repo: A,
                entry: Some(ids[1]),
                working_tree_root: false,
            }
        ))
    );
    let pending = timeline.prepare_new(unrecorded_history(A));
    timeline.bind_initial_history(A, ids[0]);
    assert_eq!(timeline.current_id(), Some(origin));
    let accepted = timeline.accept(pending.request).unwrap();
    assert_eq!(accepted.target, None);
    assert_eq!(accepted.entry, history(A, ids[0]));
    let root = timeline.current_id().unwrap();
    commit_visit(&mut timeline, origin);
    assert_eq!(steps(&timeline, Forward), [root]);
    assert!(timeline.steps(Back, live_history).next().is_none());
    assert!(timeline.steps(Forward, live_history).next().is_none());
    assert_eq!(timeline.entry(root), Some(&history(A, ids[0])));
}

#[test]
fn test_live_record_supersedes_a_restore_and_branches_from_the_committed_visit() {
    let (mut timeline, [older, origin, ahead]) = visited([
        view_at(A, "review", "older"),
        view_at(A, "review", "origin"),
        view_at(A, "review", "ahead"),
    ]);
    commit_visit(&mut timeline, origin);
    let pending = step(&mut timeline, Back);
    timeline.record(view_at(A, "review", "live"));
    assert_eq!(timeline.accept(pending.request), None);
    assert_eq!(timeline.entry(ahead), None);
    assert_eq!(steps(&timeline, Back), [origin, older]);
    let live = timeline.current_id();
    timeline.record(view_at(A, "review", "live"));
    assert_eq!(timeline.current_id(), live);
    assert_eq!(timeline.prepare_existing(ahead, None), None);
}

#[test]
fn test_visit_ids_survive_eviction_and_are_never_reused_after_closing_every_tab() {
    let ids = history_ids(NAV_HISTORY_CAP + 2);
    let mut timeline = NavTimeline::default();
    let visits: Vec<_> = ids
        .iter()
        .map(|id| {
            timeline.record(history(A, *id));
            timeline.current_id().unwrap()
        })
        .collect();
    assert!(visits.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(steps(&timeline, Back).len(), NAV_HISTORY_CAP - 1);
    assert_eq!(timeline.entry(visits[0]), None);
    assert_eq!(timeline.entry(visits[1]), None);
    assert_eq!(timeline.entry(visits[2]), Some(&history(A, ids[2])));
    let pending = step(&mut timeline, Back);
    assert_eq!(timeline.prepare_existing(visits[0], None), None);
    assert_eq!(timeline.pending(), Some(&pending));
    timeline.retain_repos(|_| false);
    assert_eq!(timeline.current_id(), None);
    assert_eq!(timeline.accept(pending.request), None);
    timeline.record(history(A, ids[0]));
    assert!(timeline.current_id().unwrap() > *visits.last().unwrap());
    assert_eq!(timeline.entry(visits[0]), None);
}

#[test]
fn test_steps_skip_unavailable_entries_and_runs_of_equal_resolved_destinations() {
    let (timeline, [first, _, second, _, history, _, _]) = visited([
        view(B, "first"),
        view_at(A, "review", "one"),
        view_at(A, "review", "two"),
        view(B, "gone"),
        unrecorded_history(A),
        view_at(A, "review", "three"),
        view_at(A, "review", "four"),
    ]);
    let opens = |entry: &Entry| match as_recorded(entry)? {
        Opens::View { id, .. } if id.local() == "gone" => None,
        Opens::View { repo, id, .. } if id.local() == "review" => Some(Opens::View {
            repo,
            id,
            place: None,
        }),
        opens => Some(opens),
    };
    assert_eq!(
        visits_in(timeline.steps(Back, opens)),
        [history, second, first]
    );
}

#[test]
fn surviving_working_tree_snapshots_share_one_step_but_require_the_exact_entry() {
    let ids = history_ids(3);
    let (timeline, [older, first, second, _]) = visited([
        view(A, "older"),
        history(A, ids[0]),
        history(A, ids[1]),
        view(A, "current"),
    ]);
    let resolve = |entry: &Entry, second_survives: bool| match entry.destination {
        Destination::History(id) => Some(Opens::History {
            repo: A,
            entry: if id == Some(ids[1]) && !second_survives {
                Some(ids[2])
            } else {
                id
            },
            working_tree_root: true,
        }),
        _ => as_recorded(entry),
    };
    assert_eq!(
        visits_in(timeline.steps(Back, |e| resolve(e, true))),
        [second, older]
    );
    assert_eq!(
        visits_in(timeline.steps(Back, |e| resolve(e, false))),
        [first, older]
    );
}

#[test]
fn test_decline_of_a_rapid_second_step_continues_beyond_that_visit() {
    let (mut timeline, [far, repeated, refused, skipped, origin]) = visited([
        view(B, "far"),
        view(A, "same"),
        view_at(A, "review", "gone"),
        view(A, "same"),
        view(B, "origin"),
    ]);
    let first = step(&mut timeline, Back);
    let second = step(&mut timeline, Back);
    assert_eq!(first.target, Some(skipped));
    assert_eq!(second.target, Some(refused));
    let rejected = timeline.decline(second.request).unwrap();
    assert_eq!(rejected.direction, Some(Back));
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(steps(&timeline, Back), [skipped, far]);
    assert_eq!(
        visits_in(timeline.steps_after(refused, Back, as_recorded)),
        [far]
    );
    assert!(timeline.entry(repeated).is_some());
    timeline.retain_repos(|repo| repo != A);
    assert!(
        timeline
            .steps_after(refused, Back, as_recorded)
            .next()
            .is_none()
    );
}

#[test]
fn test_declined_bridge_does_not_offer_another_visit_to_the_current_place() {
    let (mut timeline, [_, refused, origin]) =
        visited([view(B, "one"), view(A, "bridge"), view(B, "one")]);
    let pending = step(&mut timeline, Back);
    timeline.decline(pending.request).unwrap();
    assert!(
        timeline
            .steps_after(refused, Back, as_recorded)
            .next()
            .is_none()
    );
    assert_eq!(timeline.current_id(), Some(origin));
    assert!(steps(&timeline, Back).is_empty());
}

#[test]
fn test_pending_place_that_stops_opening_joins_neighbouring_equal_steps() {
    let (mut timeline, [far, _, bridge, origin]) = visited([
        view(B, "far"),
        view(A, "origin"),
        view(A, "bridge"),
        view(A, "origin"),
    ]);
    let pending = timeline.prepare_existing(bridge, Some(Back)).unwrap();
    let opens = |entry: &Entry| as_recorded(entry).filter(|_| *entry != pending.entry);
    assert_eq!(visits_in(timeline.steps(Back, opens)), [far]);
    assert_eq!(visits_in(timeline.steps(Forward, opens)), [origin]);
    assert_eq!(timeline.current_id(), Some(origin));
}

#[test]
fn test_reversal_prefers_the_committed_id_in_a_run_of_equivalent_visits() {
    let (mut timeline, [start, _, _, current]) = visited([
        view(A, "start"),
        view(B, "same"),
        view(A, "gone"),
        view(B, "same"),
    ]);
    let gone = view(A, "gone");
    let opens = |entry: &Entry| as_recorded(entry).filter(|_| entry != &gone);
    assert_eq!(visits_in(timeline.steps(Back, opens)), [start]);
    let pending = timeline.prepare_existing(start, Some(Back)).unwrap();
    assert_eq!(visits_in(timeline.steps(Forward, opens)), [current]);
    assert_eq!(timeline.prepare_existing(current, Some(Forward)), None);
    assert_eq!(timeline.accept(pending.request), None);
}

#[test]
fn test_decline_during_reversal_skips_equivalent_visits_on_either_side() {
    let (mut timeline, [start, bridge, _, current]) = visited([
        view(A, "same"),
        view(A, "bridge"),
        view(A, "same"),
        view(B, "current"),
    ]);
    timeline.prepare_existing(start, None).unwrap();
    let pending = step(&mut timeline, Forward);
    assert_eq!(pending.target, Some(bridge));
    timeline.decline(pending.request).unwrap();
    assert_eq!(
        visits_in(timeline.steps_after(bridge, Forward, as_recorded)),
        [current]
    );
    assert_eq!(timeline.prepare_existing(current, Some(Forward)), None);
}

#[test]
fn test_reversing_to_the_shown_place_does_not_require_it_to_reopen() {
    let shown = view_at(B, "review", "shown");
    let closed = (RepoId(3), 1);
    let (mut timeline, [_, current, _]) =
        visited([view(A, "start"), shown.clone(), view(closed, "closed")]);
    let refused = timeline.prepare_existing(current, None).unwrap();
    timeline.decline(refused.request).unwrap();
    timeline.retain_repos(|repo| repo != closed);
    assert_eq!(timeline.current_id(), Some(current));
    let back = step(&mut timeline, Back);
    assert_eq!(steps(&timeline, Forward), [current]);
    assert_eq!(
        timeline.steps(Forward, |_| None).next(),
        Some((current, shown.as_recorded()))
    );
    assert_eq!(timeline.prepare_existing(current, Some(Forward)), None);
    assert_eq!(timeline.accept(back.request), None);
}

#[test]
fn test_availability_notification_clears_only_the_owners_refused_visits() {
    let reopened = (A.0, A.1 + 1);
    let (mut timeline, [a, other, again, other_view, other_lifetime, current]) = visited([
        view_at(A, "review", "draft"),
        view_at(B, "review", "draft"),
        view_at(A, "review", "draft"),
        view_at(A, "explore", "draft"),
        view_at(reopened, "review", "draft"),
        view(A, "last"),
    ]);
    for visit in [a, again, other, other_view, other_lifetime] {
        let pending = timeline.prepare_existing(visit, None).unwrap();
        assert_eq!(timeline.decline(pending.request).unwrap().direction, None);
    }
    assert!(steps(&timeline, Back).is_empty());
    let review = view_id("review");
    timeline.places_changed(B, &review);
    assert_eq!(timeline.prepare_existing(again, None), None);
    assert_eq!(timeline.current_id(), Some(current));
    timeline.places_changed(A, &review);
    assert_eq!(steps(&timeline, Back), [again, other, a]);
    assert_eq!(timeline.prepare_existing(other_view, None), None);
    assert_eq!(timeline.prepare_existing(other_lifetime, None), None);
}

#[test]
fn test_refusing_a_representation_keeps_other_saved_visits_to_the_same_key_available() {
    let cached = |revision| {
        with_place(
            A,
            "review",
            Place::new("draft", "Draft").with_data(revision),
        )
    };
    let (mut timeline, [usable, _, refused, origin]) = visited([
        cached(7_u32),
        view(B, "between"),
        cached(8_u32),
        view(A, "origin"),
    ]);
    let fresh = timeline.prepare_new(view_at(A, "review", "draft"));
    assert_eq!(saved_place(&fresh.entry).data::<u32>(), None);
    timeline.decline(fresh.request).unwrap();
    let saved = timeline.prepare_existing(refused, Some(Back)).unwrap();
    assert_eq!(saved_place(&saved.entry).data::<u32>(), Some(&8));
    timeline.decline(saved.request).unwrap();
    assert_eq!(timeline.prepare_existing(refused, None), None);
    assert_eq!(timeline.current_id(), Some(origin));
    let older = timeline.prepare_existing(usable, None).unwrap();
    assert_eq!(saved_place(&older.entry).data::<u32>(), Some(&7));
    timeline.accept(older.request).unwrap();
    assert_eq!(timeline.current_id(), Some(usable));
}

#[test]
fn test_unvisited_direct_refusals_never_evict_a_retained_refusal() {
    let (mut timeline, [refused, origin]) =
        visited([view_at(A, "review", "draft"), view(B, "origin")]);
    let pending = timeline.prepare_existing(refused, None).unwrap();
    timeline.decline(pending.request).unwrap();
    for index in 0..NAV_HISTORY_CAP * 2 {
        let pending = timeline.prepare_new(view_at(A, "review", format!("unused/{index}")));
        timeline.decline(pending.request).unwrap();
    }
    assert_eq!(timeline.current_id(), Some(origin));
    assert!(steps(&timeline, Back).is_empty());
    assert_eq!(timeline.prepare_existing(refused, Some(Back)), None);

    let retry = timeline.prepare_new(view_at(A, "review", "draft"));
    timeline.accept(retry.request).unwrap();
    commit_visit(&mut timeline, origin);
    assert!(steps(&timeline, Back).is_empty());
    timeline.place_visited(&view_at(A, "review", "draft"));
    assert_eq!(steps(&timeline, Back), [refused]);
}

#[test]
fn test_offscreen_visit_clears_just_that_key_and_a_payload_update_keeps_refusals() {
    let draft = view_at(A, "review", "draft");
    let (mut timeline, [first, other_key, second, other_repo, origin]) = visited([
        draft.clone(),
        view_at(A, "review", "other"),
        draft.clone(),
        view_at(B, "review", "draft"),
        view(B, "origin"),
    ]);
    for visit in [first, second, other_key, other_repo] {
        let pending = timeline.prepare_existing(visit, None).unwrap();
        timeline.decline(pending.request).unwrap();
    }
    timeline.update_place(
        A,
        &view_id("review"),
        &Place::new("draft", "Renamed"),
        false,
    );
    assert!(steps(&timeline, Back).is_empty());
    let inflight = timeline.prepare_new(view(B, "next"));
    timeline.place_visited(&draft);
    assert_eq!(timeline.pending(), Some(&inflight));
    timeline.cancel_pending();
    assert_eq!(timeline.current_id(), Some(origin));
    for visit in [first, second] {
        let pending = timeline.prepare_existing(visit, None).unwrap();
        timeline.cancel_pending();
        assert_eq!(saved_place(&pending.entry).label.as_ref(), "Renamed");
    }
    for still_refused in [other_key, other_repo] {
        assert_eq!(timeline.prepare_existing(still_refused, None), None);
    }
}

#[test]
fn test_first_explicit_visit_appends_but_a_visible_update_names_the_unnamed_visit() {
    let root = view(A, "review");
    let Destination::View { id, .. } = root.destination.clone() else {
        unreachable!()
    };
    let queue = Place::new("queue", "Review queue");
    let (mut timeline, [older, unnamed, ahead]) =
        visited([view(A, "older"), root.clone(), view(B, "ahead")]);
    commit_visit(&mut timeline, unnamed);
    timeline.update_place(A, &id, &queue, false);
    timeline.update_place(B, &id, &queue, true);
    assert_eq!(timeline.entry(unnamed), Some(&root));
    timeline.update_place(A, &id, &queue, true);
    assert_eq!(timeline.current_id(), Some(unnamed));
    assert_eq!(
        timeline.entry(unnamed),
        Some(&view_at(A, "review", "queue"))
    );
    assert_eq!(steps(&timeline, Back), [older]);
    assert_eq!(steps(&timeline, Forward), [ahead]);
    timeline.update_place(A, &id, &Place::new("detail", "Detail"), true);
    assert_eq!(timeline.current(), Some(&view_at(A, "review", "queue")));

    let (mut timeline, [unnamed]) = visited([root.clone()]);
    timeline.record(view_at(A, "review", "detail"));
    assert_ne!(timeline.current_id(), Some(unnamed));
    assert_eq!(timeline.entry(unnamed), Some(&root));
    let (mut timeline, [unnamed]) = visited([root]);
    let pending = timeline.prepare_new(view_at(A, "review", "queue"));
    timeline.accept(pending.request).unwrap();
    assert_eq!(steps(&timeline, Back), [unnamed]);
}

fn saved_place(entry: &Entry) -> &Place {
    match &entry.destination {
        Destination::View {
            place: Some(place), ..
        } => place,
        _ => panic!("expected a named view"),
    }
}

#[test]
fn test_first_offscreen_report_names_a_new_pending_root_only() {
    let root = view(A, "review");
    let (mut timeline, [historical, origin]) = visited([root.clone(), view(B, "origin")]);
    let pending = timeline.prepare_new(root.clone());
    let review = view_id("review");
    let queue = Place::new("queue", "Review queue").with_data(17_u32);
    timeline.update_place(B, &review, &queue, false);
    timeline.update_place(A, &view_id("other"), &queue, false);
    assert_eq!(timeline.pending().unwrap().entry, root);
    timeline.update_place(A, &review, &queue, false);
    timeline.update_place(A, &review, &Place::new("detail", "Detail"), false);
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(timeline.entry(historical), Some(&root));
    let accepted = timeline.accept(pending.request).unwrap();
    assert_eq!(accepted.entry, view_at(A, "review", "queue"));
    assert_eq!(
        saved_place(timeline.current().unwrap()).data::<u32>(),
        Some(&17)
    );

    let existing = timeline.prepare_existing(historical, None).unwrap();
    timeline.update_place(A, &review, &queue, false);
    assert_eq!(timeline.pending().unwrap().entry, root);
    assert_eq!(timeline.entry(historical), Some(&root));
    timeline.cancel_pending();
    assert_eq!(timeline.accept(existing.request), None);
}

#[test]
fn test_update_refreshes_each_matching_payload_including_pending_work() {
    let named = view_at(A, "review", "draft");
    let Destination::View { id, .. } = &named.destination else {
        unreachable!()
    };
    let (mut timeline, [first, other_repo, second, other_view, origin]) = visited([
        named.clone(),
        view_at(B, "review", "draft"),
        named.clone(),
        view_at(A, "other", "draft"),
        view(B, "origin"),
    ]);
    let pending = timeline.prepare_existing(first, None).unwrap();
    let fresh = Place::new("draft", "Revised title").with_data(17_u32);
    timeline.update_place(A, id, &fresh, false);
    let accepted = timeline.accept(pending.request).unwrap();
    for entry in [
        &accepted.entry,
        timeline.entry(first).unwrap(),
        timeline.entry(second).unwrap(),
    ] {
        assert_eq!(saved_place(entry).label.as_ref(), "Revised title");
        assert_eq!(saved_place(entry).data::<u32>(), Some(&17));
    }
    for visit in [other_repo, other_view] {
        assert_eq!(
            saved_place(timeline.entry(visit).unwrap()).data::<u32>(),
            None
        );
    }
    commit_visit(&mut timeline, origin);
    let pending = timeline.prepare_new(named.clone());
    timeline.update_place(A, id, &fresh, false);
    timeline.accept(pending.request).unwrap();
    assert_eq!(
        saved_place(timeline.current().unwrap()).data::<u32>(),
        Some(&17)
    );
}

#[test]
fn test_rewriting_the_current_visit_joins_neighbouring_steps_and_keeps_their_ids() {
    let (mut timeline, [left, middle, right]) =
        visited([view(A, "same"), view(A, "middle"), view(A, "same")]);
    commit_visit(&mut timeline, middle);
    let request = timeline.prepare_existing(left, None).unwrap();
    timeline.rewrite_current(view(B, "wrong-repo"));
    assert_eq!(timeline.current(), Some(&view(A, "middle")));
    timeline.rewrite_current(view(A, "same"));
    assert_eq!(timeline.current_id(), Some(middle));
    assert_eq!(timeline.pending(), None);
    assert_eq!(timeline.accept(request.request), None);
    assert_eq!(timeline.entry(left), Some(&view(A, "same")));
    assert_eq!(timeline.entry(right), Some(&view(A, "same")));
    assert!(steps(&timeline, Back).is_empty());
    assert!(steps(&timeline, Forward).is_empty());
}

#[test]
fn test_pruning_preserves_exact_target_or_cancels_when_the_target_is_coalesced() {
    let (mut timeline, [left, _, middle, _, right, far]) = visited([
        view(A, "same"),
        view(B, "one"),
        view(A, "same"),
        view(B, "two"),
        view(A, "same"),
        view(A, "far"),
    ]);
    commit_visit(&mut timeline, middle);
    let pending = timeline.prepare_existing(right, None).unwrap();
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.current_id(), Some(middle));
    assert_eq!(timeline.accept(pending.request), None);
    assert_eq!(timeline.entry(left), Some(&view(A, "same")));
    assert_eq!(timeline.entry(right), Some(&view(A, "same")));
    assert_eq!(steps(&timeline, Forward), [far]);

    let (mut timeline, [_, target, _, origin]) = visited([
        view(B, "gone"),
        view(A, "target"),
        view(B, "closed"),
        view(A, "origin"),
    ]);
    let pending = timeline.prepare_existing(target, None).unwrap();
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.current_id(), Some(origin));
    timeline.accept(pending.request).unwrap();
    assert_eq!(timeline.current_id(), Some(target));
    assert_eq!(steps(&timeline, Forward), [origin]);
}

#[test]
fn test_closing_the_current_repo_selects_a_previous_visit_or_the_first_survivor() {
    let (mut timeline, [first, closed, after]) =
        visited([view(A, "one"), view(B, "closed"), view(A, "after")]);
    commit_visit(&mut timeline, closed);
    let pending = timeline.prepare_existing(after, None).unwrap();
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.current_id(), Some(first));
    assert_eq!(timeline.accept(pending.request), None);
    assert_eq!(steps(&timeline, Forward), [after]);

    let (mut timeline, [closed, first]) = visited([view(B, "closed"), view(A, "one")]);
    commit_visit(&mut timeline, closed);
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.current_id(), Some(first));
}

#[test]
fn test_closing_an_unrelated_tab_keeps_a_pending_visit_when_equal_neighbours_join() {
    let (mut timeline, [earlier, _, target, origin]) = visited([
        view(A, "same"),
        view(B, "closed"),
        view(A, "same"),
        view(A, "origin"),
    ]);
    let pending = timeline.prepare_existing(target, Some(Back)).unwrap();
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(timeline.pending(), Some(&pending));
    assert_eq!(timeline.entry(earlier), Some(&view(A, "same")));
    timeline.accept(pending.request).unwrap();
    assert_eq!(timeline.current_id(), Some(target));
    assert!(steps(&timeline, Back).is_empty());
}

#[test]
fn test_pruning_keeps_a_queued_retry_id_even_when_its_neighbour_opens_the_same_place() {
    let (mut timeline, [origin, earlier, closed, later]) = visited([
        view(A, "origin"),
        view(A, "same"),
        view(B, "closed"),
        view(A, "same"),
    ]);
    commit_visit(&mut timeline, origin);
    let pending = timeline.prepare_existing(closed, Some(Forward)).unwrap();
    let (retry, _) = timeline
        .steps_after(closed, Forward, as_recorded)
        .next()
        .unwrap();
    assert_eq!(retry, later);
    timeline.retain_repos(|repo| repo == A);
    assert_eq!(timeline.accept(pending.request), None);
    assert_eq!(steps(&timeline, Forward), [earlier]);
    let next = timeline.prepare_existing(retry, Some(Forward)).unwrap();
    timeline.accept(next.request).unwrap();
    assert_eq!(timeline.current_id(), Some(later));
    assert_eq!(steps(&timeline, Back), [origin]);
}

#[test]
fn test_history_jump_groups_publications_until_its_acknowledgement() {
    let ids = history_ids(4);
    let (mut timeline, [origin]) = visited([view(B, "review")]);
    let jump = timeline.jump_to(history(A, ids[0]));
    let grouped = timeline.current_id().unwrap();
    timeline.record(history(A, ids[1]));
    timeline.acknowledge(None);
    timeline.acknowledge(Some(NavRequestId(jump.0 - 1)));
    timeline.rewrite_current(history(A, ids[2]));
    assert_eq!(timeline.current_id(), Some(grouped));
    assert_eq!(timeline.current(), Some(&history(A, ids[2])));
    assert_eq!(steps(&timeline, Back), [origin]);
    timeline.acknowledge(Some(NavRequestId(jump.0 + 1)));
    timeline.record(history(A, ids[3]));
    assert_eq!(steps(&timeline, Back), [grouped, origin]);
}

#[test]
fn test_cross_repo_reveal_finishes_in_the_visit_committed_by_activation() {
    let ids = history_ids(3);
    let (mut timeline, [origin]) = visited([view(A, "review")]);
    let activation = timeline.prepare_new(history(B, ids[0]));
    timeline.accept_history_reveal(activation.request).unwrap();
    let landing = timeline.current_id().unwrap();

    let group = timeline
        .continue_accepted_history(activation.request)
        .unwrap();
    assert_eq!(timeline.continue_accepted_history(activation.request), None);
    timeline.rewrite_current(history(B, ids[1]));
    timeline.record(history(B, ids[2]));
    timeline.acknowledge(Some(group));

    assert_eq!(timeline.current_id(), Some(landing));
    assert_eq!(timeline.entry(landing), Some(&history(B, ids[2])));
    assert_eq!(steps(&timeline, Back), [origin]);
}

#[test]
fn test_later_input_at_the_same_visit_cancels_the_deferred_reveal() {
    let ids = history_ids(2);
    let (mut timeline, [origin]) = visited([view(A, "review")]);
    let activation = timeline.prepare_new(history(B, ids[0]));
    timeline.accept_history_reveal(activation.request).unwrap();
    let landing = timeline.current_id().unwrap();

    timeline.interrupt();
    assert_eq!(timeline.current_id(), Some(landing));
    assert_eq!(timeline.continue_accepted_history(activation.request), None);
    timeline.record(history(B, ids[1]));
    assert_eq!(timeline.entry(landing), Some(&history(B, ids[0])));
    assert_eq!(steps(&timeline, Back), [landing, origin]);
}

#[test]
fn test_an_ordinary_open_and_an_acknowledged_reveal_cannot_resume_a_jump() {
    let ids = history_ids(2);
    let (mut timeline, _) = visited([view(A, "review")]);
    let direct = timeline.prepare_new(history(B, ids[0]));
    timeline.accept(direct.request).unwrap();
    assert_eq!(timeline.continue_accepted_history(direct.request), None);

    let reveal = timeline.prepare_new(history(A, ids[1]));
    timeline.accept_history_reveal(reveal.request).unwrap();
    timeline.acknowledge(Some(reveal.request));
    assert_eq!(timeline.continue_accepted_history(reveal.request), None);
}

#[test]
fn test_starting_a_jump_at_current_preserves_the_original_visit_and_forward_if_it_stays() {
    let ids = history_ids(2);
    let (mut timeline, [origin, ahead]) = visited([history(A, ids[0]), view(B, "ahead")]);
    commit_visit(&mut timeline, origin);
    let jump = timeline.jump_to(history(A, ids[0]));
    timeline.acknowledge(Some(jump));
    assert_eq!(timeline.current_id(), Some(origin));
    assert_eq!(steps(&timeline, Forward), [ahead]);
    let jump = timeline.jump_to(history(A, ids[0]));
    timeline.rewrite_current(history(A, ids[1]));
    assert_eq!(steps(&timeline, Back), [origin]);
    timeline.record(history(A, ids[0]));
    timeline.acknowledge(Some(jump));
    assert_eq!(timeline.current_id(), Some(origin));
    assert!(steps(&timeline, Back).is_empty());
}

#[test]
fn test_direct_history_input_interrupts_grouping_even_in_the_same_repository() {
    let ids = history_ids(3);
    let (mut timeline, [origin]) = visited([view(A, "review")]);
    let jump = timeline.jump_to(history(A, ids[0]));
    timeline.record(history(A, ids[1]));
    let grouped = timeline.current_id().unwrap();
    timeline.interrupt();
    timeline.record(history(A, ids[2]));
    timeline.acknowledge(Some(jump));
    assert_eq!(timeline.entry(grouped), Some(&history(A, ids[1])));
    assert_eq!(steps(&timeline, Back), [grouped, origin]);
    let pending = step(&mut timeline, Back);
    timeline.interrupt();
    assert_eq!(timeline.accept(pending.request), None);
}

#[test]
fn test_intermediate_view_on_tab_activation_belongs_to_the_live_history_jump() {
    let ids = history_ids(2);
    let (mut timeline, [origin]) = visited([view(A, "origin")]);
    let jump = timeline.jump_to(history(B, ids[0]));
    let grouped = timeline.current_id().unwrap();
    timeline.record(view_at(B, "review", "last-shown"));
    timeline.record(history(B, ids[1]));
    timeline.acknowledge(Some(jump));
    assert_eq!(timeline.current_id(), Some(grouped));
    assert_eq!(timeline.current(), Some(&history(B, ids[1])));
    assert_eq!(steps(&timeline, Back), [origin]);
}

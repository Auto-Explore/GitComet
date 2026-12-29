use super::{
    AppStore, DiffRenderer, Entity, Msg, REPO, View, click, closing_code,
    draw_and_drain_test_window, git_output, merge_window, open_text_resolver, pick_conflict,
    result_input, result_text, type_at_end, wait_for, wait_for_conflict_save,
    wait_for_full_conflict, wait_for_merge, without_sides,
};
use crate::view::GitCometViewMode;
use crate::view::conflict_resolver::document::{MergeAction, MergeSide};
use crate::view::panes::diff::input::DiffPaneInput;
use gitcomet_core::filesystem::DiskVersion;
use gitcomet_core::text_format::{TextEncoding, TextFormat};
use gitcomet_state::model::{ConflictFileLoadMode, Loadable, RepoId, RepoState};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

fn pick_ours(
    cx: &mut gpui::VisualTestContext,
    renderer: &Entity<DiffRenderer>,
    view: &View,
    store: &AppStore,
) {
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pick_conflict(pane, 0, MergeAction::TakeOnly(MergeSide::Local), cx);
        })
    });
    wait_for_full_conflict(cx, view, store);
    draw_and_drain_test_window(cx);
}

#[gpui::test]
fn the_resolver_forgets_the_confirmed_encoding_on_explicit_reopen(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    cx.update(|_, app| renderer.update(app, |pane, cx| pane.set_save_text_format(LATIN, cx)));
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert_eq!(pane.conflict_output_text_format().unwrap().format, LATIN);
            pane.set_text_encoding_override(Some(TextEncoding::UTF_8), cx);
            assert!(pane.conflict_resolver.output_saved_format.is_none());
        })
    });
    wait_for(cx, &view, &store, "reopen as UTF-8", |repo| {
        repo.diff_state.selected_encoding_override() == Some(TextEncoding::UTF_8)
            && matches!(repo.conflict_state.conflict_file, Loadable::Ready(Some(_)))
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(
            pane.conflict_output_text_format().unwrap().format.encoding,
            TextEncoding::UTF_8
        );
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_discards_a_reply_from_a_previous_opening_of_the_same_path(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let mut reopened = (*store.snapshot()).clone();
    let repo = &mut reopened.repos[0];
    let mut fresh = RepoState::new_opening(repo.id, repo.spec.clone());
    fresh.status = repo.status.clone();
    fresh.diff_state = repo.diff_state.clone();
    fresh.conflict_state = repo.conflict_state.clone();
    let new_lifetime = fresh.lifetime();
    *repo = fresh;
    cx.update(|_, app| {
        let paused = store.pause_worker_for_test();
        renderer.update(app, |pane, cx| {
            pane.save_worktree_resolution(REPO, "a.txt".into(), false, cx);
            assert!(pane.conflict_save_pending());
            pane.apply_input(DiffPaneInput::selected(reopened.into()), cx);
            assert!(!pane.conflict_save_pending());
            assert!(pane.conflict_resolver.path.is_some());
            type_at_end(pane, "new opening\n", cx);
        });
        drop(paused);
    });
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(pane.active_repo().unwrap().lifetime(), new_lifetime);
        assert!(pane.conflict_resolved_output_is_modified());
        // What was decided in the previous opening went with it.
        assert_eq!(result_text(pane, app), "base\nnew opening\n");
        assert!(
            pane.conflict_resolver
                .loaded_file
                .as_ref()
                .unwrap()
                .current
                .as_ref()
                .unwrap()
                .contains("<<<<<<<")
        );
    });
    finish(cx, &view, &store);
}

fn finish(cx: &mut gpui::VisualTestContext, view: &View, store: &AppStore) {
    store.dispatch(Msg::CloseRepo { repo_id: REPO });
    crate::view::test_support::drain_store_worker(view, cx);
}

const LATIN: TextFormat = TextFormat {
    encoding: TextEncoding::WINDOWS_1252,
    bom: false,
};

#[gpui::test]
fn the_resolver_advances_only_the_submitted_revision(cx: &mut gpui::TestAppContext) {
    save_later_edits(cx, false);
}

#[gpui::test]
fn the_resolver_keeps_new_edits_after_the_submitted_revision_is_staged(
    cx: &mut gpui::TestAppContext,
) {
    save_later_edits(cx, true);
}

#[gpui::test]
fn the_resolver_reloads_a_retained_draft_after_staging(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = save_while_typing(cx, true);
    assert!(
        store.snapshot().repos[0]
            .conflict_state
            .conflict_file_path
            .is_none()
    );
    click(cx, "conflict_reload_disk");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    wait_for(cx, &view, &store, "reload after staging", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(!pane.conflict_resolved_output_is_modified());
        assert!(pane.conflicted_worktree_target().is_none());
        assert_eq!(pane.unsaved_resolutions().count(), 0);
    });
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"ours\n");
    finish(cx, &view, &store);
}

fn save_while_typing(
    cx: &mut gpui::TestAppContext,
    stage: bool,
) -> (
    tempfile::TempDir,
    AppStore,
    View,
    Entity<DiffRenderer>,
    &mut gpui::VisualTestContext,
) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let path = dir.path().join("a.txt");
    let before = store.snapshot().repos[0].ops_rev;
    assert!(
        cx.update(|_, app| renderer.read(app).conflict_resolved_output_is_modified()),
        "the side choice must stay dirty across the full conflict load"
    );
    cx.update(|_, app| {
        let paused = store.pause_worker_for_test();
        renderer.update(app, |pane, cx| {
            pane.save_worktree_resolution(REPO, "a.txt".into(), stage, cx);
            assert!(pane.conflict_save_pending());
            assert!(pane.conflict_resolved_output_is_modified());
            type_at_end(pane, "later\n", cx);
            pane.set_save_text_format(LATIN, cx);
            pane.save_worktree_resolution(REPO, "a.txt".into(), false, cx);
        });
        view.update(app, |view, cx| {
            assert!(view.request_late_close_guards(
                &crate::view::TerminalShutdownAction::CloseRepo { repo_id: REPO },
                cx
            ));
            assert!(view.pending_close_guard_prompt.is_none());
        });
        drop(paused);
    });
    wait_for_conflict_save(cx, &view);
    wait_for(cx, &view, &store, "one save", |repo| {
        repo.ops_rev >= before + 2 && repo.local_actions_in_flight == 0
    });
    if stage {
        wait_for(
            cx,
            &view,
            &store,
            "staged conflict refresh",
            |repo| matches!(&repo.status, gitcomet_state::model::Loadable::Ready(status) if status.unstaged.is_empty()),
        );
    }
    assert_eq!(store.snapshot().repos[0].ops_rev, before + 2);
    assert_eq!(fs::read(&path).unwrap(), b"ours\n");
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "ours\nlater\n");
        assert_eq!(pane.conflict_resolver.output_save_format, Some(LATIN));
        assert!(
            view.read(app)
                .late_close_guard_reasons(
                    &crate::view::TerminalShutdownAction::CloseRepo { repo_id: REPO },
                    app
                )
                .iter()
                .any(|message| message.contains("a.txt"))
        );
    });
    (dir, store, view, renderer, cx)
}

fn save_later_edits(cx: &mut gpui::TestAppContext, stage: bool) {
    let (dir, store, view, renderer, cx) = save_while_typing(cx, stage);
    if !stage {
        // A watcher has read the first write, but the pane still shows the
        // previous snapshot when the user submits the second write.
        let previous = store.snapshot().repos[0].conflict_state.load_request();
        store.dispatch(Msg::LoadConflictFile {
            repo_id: REPO,
            path: "a.txt".into(),
            mode: ConflictFileLoadMode::Full,
        });
        super::super::shortcuts::wait_until(cx, "first save read back by the store", |_| {
            let snapshot = store.snapshot();
            let conflict = &snapshot.repos[0].conflict_state;
            conflict.load_request() != previous
                && matches!(&conflict.conflict_file, Loadable::Ready(Some(file)) if file.current.as_deref() == Some("ours\n"))
        });
    }
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(
        fs::read(dir.path().join("a.txt")).unwrap(),
        b"ours\nlater\n"
    );
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(!pane.conflict_resolved_output_is_modified());
        assert_eq!(pane.conflict_resolver.output_save_format, None);
        if pane.conflict_resolver.repo_id == Some(REPO) {
            assert_eq!(result_text(pane, app), "ours\nlater\n");
            assert_eq!(pane.conflict_output_text_format().unwrap().format, LATIN);
        } else {
            assert!(stage, "only resolved conflicts should leave the resolver");
        }
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_preserves_the_pending_encoding_on_write_failure(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let path = dir.path().join("a.txt");
    cx.update(|_, app| renderer.update(app, |pane, cx| pane.set_save_text_format(LATIN, cx)));
    fs::write(&path, "other program\n").unwrap();
    click(cx, "conflict_save");
    wait_for(cx, &view, &store, "stale write failure", |repo| {
        repo.local_actions_in_flight == 0
            && repo
                .feedback
                .last_error
                .as_deref()
                .is_some_and(|error| error.contains("changed on disk"))
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(&path).unwrap(), b"other program\n");
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        assert_eq!(pane.conflict_resolver.output_save_format, Some(LATIN));
        assert_eq!(result_text(pane, app), "ours\n");
    });
    click(cx, "conflict_reload_disk");
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("Cancel");
    draw_and_drain_test_window(cx);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(result_text(pane, app), "ours\n");
        assert_eq!(pane.conflict_resolver.output_save_format, Some(LATIN));
    });

    click(cx, "conflict_reload_disk");
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    wait_for(cx, &view, &store, "confirmed disk reload", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
            && repo.conflict_state.conflict_file.ready().is_some()
    });
    assert_eq!(fs::read(&path).unwrap(), b"other program\n");
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert_eq!(result_text(pane, cx), "other program\n");
            assert!(!pane.conflict_resolved_output_is_modified());
            assert_eq!(pane.conflict_resolver.output_save_format, None);
            result_input(pane, cx).update(cx, |input, cx| {
                input.replace_utf8_range(0..0, "updated by ", cx)
            });
        })
    });
    draw_and_drain_test_window(cx);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(&path).unwrap(), b"updated by other program\n");
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_retries_staging_without_replacing_the_written_file(cx: &mut gpui::TestAppContext) {
    retry_after_failed_stage(cx, false);
}

#[gpui::test]
fn the_resolver_can_change_bulk_choice_after_a_failed_stage(cx: &mut gpui::TestAppContext) {
    retry_after_failed_stage(cx, true);
}

fn retry_after_failed_stage(cx: &mut gpui::TestAppContext, change: bool) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let path = dir.path().join("a.txt");
    let lock = dir.path().join(".git/index.lock");
    fs::write(&lock, "busy").unwrap();
    let before = store.snapshot().repos[0].ops_rev;
    click(cx, "conflict_save_stage");
    wait_for(cx, &view, &store, "failed stage", |repo| {
        repo.ops_rev >= before + 2
            && repo.local_actions_in_flight == 0
            && repo.feedback.last_error.is_some()
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(&path).unwrap(), b"ours\n");
    let written = DiskVersion::read(&path).unwrap();
    assert!(!git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty());
    assert!(!cx.update(|_, app| renderer.read(app).conflict_resolved_output_is_modified()));
    fs::remove_file(lock).unwrap();
    cx.update(|_, app| crate::view::test_support::dismiss_error_toasts(&view, app));
    draw_and_drain_test_window(cx);
    if change {
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                let remote = MergeAction::TakeOnly(MergeSide::Remote);
                assert!(
                    pane.merge_pick_everywhere(remote, cx),
                    "the submitted side can still be changed"
                );
                assert_eq!(result_text(pane, cx), "theirs\n");
            });
        });
        assert!(cx.update(|_, app| renderer.read(app).conflict_resolved_output_is_modified()));
        draw_and_drain_test_window(cx);
    }
    click(cx, "conflict_save_stage");
    wait_for(cx, &view, &store, "stage retry", |repo| {
        repo.ops_rev >= before + 4 && repo.local_actions_in_flight == 0
    });
    assert!(git_output(dir.path(), &["ls-files", "--unmerged"]).is_empty());
    if change {
        assert_eq!(fs::read(path).unwrap(), b"theirs\n");
        assert_eq!(git_output(dir.path(), &["show", ":a.txt"]), b"theirs\n");
    } else {
        assert_eq!(DiskVersion::read(&path).unwrap(), written);
    }
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_accepts_markers_restored_after_a_save_is_confirmed(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let path = dir.path().join("a.txt");
    let markers = fs::read_to_string(&path).unwrap();
    pick_ours(cx, &renderer, &view, &store);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    let refresh = |cx: &mut gpui::VisualTestContext, expected: &str| {
        store.dispatch(Msg::LoadConflictFile {
            repo_id: REPO,
            path: "a.txt".into(),
            mode: ConflictFileLoadMode::Full,
        });
        wait_for(
            cx,
            &view,
            &store,
            "updated worktree contents",
            |repo| matches!(&repo.conflict_state.conflict_file, Loadable::Ready(Some(file)) if file.current.as_deref() == Some(expected)),
        );
    };
    refresh(cx, "ours\n");
    fs::write(&path, &markers).unwrap();
    refresh(cx, &markers);
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(
            pane.conflict_resolver
                .loaded_file
                .as_ref()
                .unwrap()
                .current
                .as_deref(),
            Some(markers.as_str())
        );
        assert!(!pane.conflict_resolved_output_is_modified());
    });
    let reopened = wait_for_merge(cx, &view, 1);
    assert_eq!(
        (reopened.result.as_str(), reopened.open.len()),
        ("base\n", 1)
    );
    pick_ours(cx, &renderer, &view, &store);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(&path).unwrap(), b"ours\n");
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_protects_the_confirmed_baseline_and_new_edits_across_refreshes(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let mut stale = (*store.snapshot()).clone();
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let repo = &mut stale.repos[0];
            repo.conflict_state.conflict_rev += 71;
            pane.apply_input(DiffPaneInput::selected(stale.clone().into()), cx);
            assert_eq!(
                pane.conflict_resolver
                    .loaded_file
                    .as_ref()
                    .unwrap()
                    .current
                    .as_deref(),
                Some("ours\n")
            );
            type_at_end(pane, "later\n", cx);
        })
    });
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let repo = &mut stale.repos[0];
            repo.conflict_state.conflict_rev += 1;
            let Loadable::Ready(Some(file)) = &mut repo.conflict_state.conflict_file else {
                panic!()
            };
            file.current = Some("external\n".into());
            file.current_bytes = Some(b"external\n".as_slice().into());
            pane.apply_input(DiffPaneInput::selected(stale.into()), cx);
            assert_eq!(result_text(pane, cx), "ours\nlater\n");
            assert!(pane.conflict_resolved_output_is_modified());
            assert_eq!(
                pane.conflict_resolver
                    .loaded_file
                    .as_ref()
                    .unwrap()
                    .current
                    .as_deref(),
                Some("ours\n")
            );
        })
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_keeps_the_pending_origin_on_a_tab_switch(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let away = switched(&store.snapshot());
    cx.update(|_, app| {
        let paused = store.pause_worker_for_test();
        renderer.update(app, |pane, cx| {
            pane.save_worktree_resolution(REPO, "a.txt".into(), false, cx);
            type_at_end(pane, "later\n", cx);
            pane.apply_input(away, cx);
            assert_eq!(pane.active_repo_id(), Some(RepoId(42)));
            assert!(!pane.conflict_save_pending());
        });
        view.update(app, |view, cx| {
            assert!(view.request_late_close_guards(
                &crate::view::TerminalShutdownAction::CloseRepo { repo_id: REPO },
                cx
            ));
            assert!(view.pending_close_guard_prompt.is_none());
        });
        drop(paused);
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"ours\n");
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "ours\nlater\n");
    });
    finish(cx, &view, &store);
}

fn switched(state: &gitcomet_state::model::AppState) -> DiffPaneInput {
    let mut away = state.clone();
    let other = RepoId(42);
    let spec = away.repos[0].spec.clone();
    away.repos.push(RepoState::new_opening(other, spec));
    away.active_repo = Some(other);
    DiffPaneInput::selected(away.into())
}

#[gpui::test]
fn the_resolver_keeps_its_unresolved_blocks_and_side_picks_across_tab_changes(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};
    use gitcomet_core::domain::{DiffArea, FileConflictKind};
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let mut state = (*store.snapshot()).clone();
    let base = "base\ncommon\nbase2\n";
    let ours = "ours\ncommon\nours2\n";
    let theirs = "theirs\ncommon\ntheirs2\n";
    let current = "<<<<<<< ours\nours\n=======\ntheirs\n>>>>>>> theirs\ncommon\n<<<<<<< ours\nours2\n=======\ntheirs2\n>>>>>>> theirs\n";
    let path = std::path::Path::new("two.txt");
    let mut repo = super::super::conflict_compare_repo_state(
        REPO,
        dir.path(),
        path,
        base,
        ours,
        theirs,
        current,
    );
    super::super::set_test_conflict_status(&mut repo, path, DiffArea::Unstaged);
    repo.conflict_state.conflict_session = Some(
        ConflictSession::from_stage_inputs_with_current(
            path.to_owned(),
            FileConflictKind::BothModified,
            ConflictPayload::Text(base.into()),
            ConflictPayload::Text(ours.into()),
            ConflictPayload::Text(theirs.into()),
            Some(ConflictPayload::Text(current.into())),
        )
        .into(),
    );
    state.repos[0] = repo;
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            let open = |pane: &DiffRenderer, cx: &gpui::App| {
                pane.conflict_save_check(cx).unresolved_blocks
            };
            pane.apply_input(DiffPaneInput::selected(state.clone().into()), cx);
            assert_eq!(open(pane, cx), 2);
            pick_conflict(pane, 0, MergeAction::TakeOnly(MergeSide::Local), cx);
            assert_eq!(open(pane, cx), 1);
            assert_eq!(result_text(pane, cx), "ours\ncommon\nbase2\n");
            pane.apply_input(switched(&state), cx);
            assert!(pane.merge_view().is_none());
            pane.apply_input(DiffPaneInput::selected(state.into()), cx);
            assert_eq!(result_text(pane, cx), "ours\ncommon\nbase2\n");
            assert_eq!(open(pane, cx), 1);
            pick_conflict(pane, 1, MergeAction::TakeOnly(MergeSide::Remote), cx);
            assert_eq!(open(pane, cx), 0);
            assert_eq!(result_text(pane, cx), "ours\ncommon\ntheirs2\n");
        });
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_parks_an_encoding_choice_and_its_lossy_baseline_separately(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::text_format::{SideKind, TextAttributes, decode_bytes};
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    let mut state = (*wait_for_full_conflict(cx, &view, &store)).clone();
    let encoding = TextEncoding::from_label("shift_jis").unwrap();
    let format = decode_bytes(
        b"\x87\x90\n",
        SideKind::Worktree,
        &TextAttributes::default(),
        Some(encoding),
    )
    .format;
    let conflict = &mut state.repos[0].conflict_state;
    let session = conflict.conflict_session.as_mut().unwrap();
    Arc::make_mut(session).output_format = Some(format);
    conflict.conflict_rev += 1;
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.apply_input(switched(&state), cx);
            pane.apply_input(DiffPaneInput::selected(state.clone().into()), cx);
            assert!(pane.conflict_output_text_format().unwrap().lossy);
            pane.set_save_text_format(TextFormat::UTF_8, cx);
            pane.apply_input(switched(&state), cx);
            pane.apply_input(DiffPaneInput::selected(state.into()), cx);
            assert_eq!(
                pane.conflict_resolver.output_save_format,
                Some(TextFormat::UTF_8)
            );
            pane.set_save_text_format(format.format, cx);
            assert!(
                pane.conflict_output_bytes_for_save("≒\n".into(), cx)
                    .is_none()
            );
        });
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_updates_the_disk_baseline_on_a_clean_bom_only_reload(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    let original = wait_for_full_conflict(cx, &view, &store);
    let mut state = (*original).clone();
    let conflict = &mut state.repos[0].conflict_state;
    let Loadable::Ready(Some(file)) = &mut conflict.conflict_file else {
        panic!()
    };
    let raw = [
        b"\xef\xbb\xbf".as_slice(),
        file.current.as_ref().unwrap().as_bytes(),
    ]
    .concat();
    file.current_bytes = Some(raw.clone().into());
    conflict.conflict_rev += 1;
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.apply_input(switched(&original), cx);
            pane.apply_input(DiffPaneInput::selected(original), cx);
            assert_ne!(
                pane.conflict_resolver
                    .loaded_file
                    .as_ref()
                    .unwrap()
                    .current_bytes
                    .as_deref(),
                Some(raw.as_slice())
            );
            pane.apply_input(DiffPaneInput::selected(state.into()), cx);
            assert_eq!(
                pane.conflict_resolver
                    .loaded_file
                    .as_ref()
                    .unwrap()
                    .current_bytes
                    .as_deref(),
                Some(raw.as_slice())
            );
        });
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_blocks_moving_only_the_origin_of_a_visible_or_parked_draft(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    cx.update(|window, app| {
        for parked in [false, true] {
            if parked {
                renderer.update(app, |pane, cx| {
                    pane.apply_input(switched(&store.snapshot()), cx);
                });
            }
            for (repo_id, expected) in [(REPO, true), (RepoId(42), false)] {
                let action = crate::view::UnsavedFileEditsAction::MoveRepo {
                    window_id: window.window_handle().window_id(),
                    repo_id,
                    path: dir.path().to_owned(),
                    target_workspace: None,
                };
                view.update(app, |view, cx| {
                    assert_eq!(view.request_unsaved_file_edits_prompt(action, cx), expected);
                });
            }
        }
    });
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_rejoins_text_choices_after_status_row_selection(cx: &mut gpui::TestAppContext) {
    rejoin_text_choice(cx, false);
}

#[gpui::test]
fn the_resolver_rejoins_choices_after_an_identical_file_replacement(cx: &mut gpui::TestAppContext) {
    rejoin_text_choice(cx, true);
}

fn rejoin_text_choice(cx: &mut gpui::TestAppContext, replace: bool) {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let (dir, store, view, renderer, cx) = super::open_resolver_on(cx, |dir| {
        super::conflicted_merge_files(dir, false, &["a.txt", "b.txt"]);
    });
    pick_ours(cx, &renderer, &view, &store);
    let select = |cx: &mut gpui::VisualTestContext, name: &str| {
        store.dispatch(if replace {
            Msg::SelectDiff {
                repo_id: REPO,
                target: DiffTarget::working_tree(name.into(), DiffArea::Unstaged),
            }
        } else {
            Msg::SelectConflictDiff {
                repo_id: REPO,
                path: name.into(),
            }
        });
        wait_for(
            cx,
            &view,
            &store,
            "the selected conflict",
            |repo| matches!(&repo.conflict_state.conflict_file, Loadable::Ready(Some(file)) if file.path.as_path() == std::path::Path::new(name)),
        );
    };
    select(cx, "b.txt");
    let path = dir.path().join("a.txt");
    if replace {
        let copy = dir.path().join("copy.txt");
        fs::copy(&path, &copy).unwrap();
        fs::rename(copy, &path).unwrap();
    }
    select(cx, "a.txt");
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert_eq!(result_text(pane, app), "ours\n");
        assert!(pane.conflict_resolved_output_is_modified());
    });
    wait_for_full_conflict(cx, &view, &store);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(path).unwrap(), b"ours\n");
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_rejoins_a_fresh_session_after_editing_another_conflicted_file(
    cx: &mut gpui::TestAppContext,
) {
    use gitcomet_core::domain::{DiffArea, DiffTarget};
    let (dir, store, view, renderer, cx) = super::open_resolver_on(cx, |dir| {
        super::conflicted_merge_files(dir, false, &["a.txt", "b.txt"]);
    });
    pick_ours(cx, &renderer, &view, &store);
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            result_input(pane, cx).update(cx, |input, cx| input.replace_utf8_range(2..2, "!", cx));
        })
    });
    draw_and_drain_test_window(cx);
    let select = |cx: &mut gpui::VisualTestContext, file: &str| {
        store.dispatch(Msg::SelectDiff {
            repo_id: REPO,
            target: DiffTarget::working_tree(file.into(), DiffArea::Unstaged),
        });
        wait_for(
            cx,
            &view,
            &store,
            &format!("selecting the conflict at {file}"),
            |repo| matches!(&repo.conflict_state.conflict_file, Loadable::Ready(Some(loaded)) if loaded.path.as_path()==std::path::Path::new(file)),
        );
        draw_and_drain_test_window(cx);
    };
    select(cx, "b.txt");
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert_eq!(pane.conflict_save_check(cx).unresolved_blocks, 1)
        });
    });
    select(cx, "a.txt");
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            assert_eq!(result_text(pane, cx), "ou!rs\n");
            assert_eq!(pane.conflict_save_check(cx).unresolved_blocks, 0);
            assert!(pane.conflict_resolved_output_is_modified());
        })
    });
    wait_for_full_conflict(cx, &view, &store);
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(std::fs::read(dir.path().join("a.txt")).unwrap(), b"ou!rs\n");
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_sees_a_clean_reload_between_fingerprint_windows(cx: &mut gpui::TestAppContext) {
    let (_dir, store, view, renderer, cx) = open_text_resolver(cx);
    let mut state = (*wait_for_full_conflict(cx, &view, &store)).clone();
    for &byte in b"ab" {
        let mut raw = vec![b'a'; 4096];
        raw[300] = byte;
        let conflict = &mut state.repos[0].conflict_state;
        let Loadable::Ready(Some(file)) = &mut conflict.conflict_file else {
            panic!()
        };
        file.current_bytes = Some(raw.clone().into());
        file.current = Some(String::from_utf8(raw.clone()).unwrap().into());
        conflict.conflict_rev += 1;
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                pane.apply_input(DiffPaneInput::selected(state.clone().into()), cx);
                assert_eq!(
                    pane.conflict_resolver
                        .loaded_file
                        .as_ref()
                        .unwrap()
                        .current_bytes
                        .as_ref()
                        .unwrap()[300],
                    byte
                );
                assert_eq!(
                    pane.conflict_resolver
                        .loaded_file
                        .as_ref()
                        .unwrap()
                        .current
                        .as_ref()
                        .unwrap()
                        .as_bytes()[300],
                    byte
                );
            })
        });
    }
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_resolver_keeps_edits_made_while_reloading_from_disk(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    let path = dir.path().join("a.txt");
    fs::write(&path, "other program\n").unwrap();
    click(cx, "conflict_reload_disk");
    let paused = store.pause_worker_for_test();
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            result_input(pane, cx).update(cx, |input, cx| {
                input.replace_utf8_range(0..0, "new ", cx);
            });
        });
    });
    drop(paused);
    wait_for(cx, &view, &store, "disk read finished", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
            && repo.conflict_state.conflict_file.ready().is_some()
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "new ours\n");
    });
    click(cx, "conflict_save");
    wait_for_conflict_save(cx, &view);
    assert_eq!(fs::read(path).unwrap(), b"other program\n");
    finish(cx, &view, &store);
}

/// The store may still say something else about the file that is given up.
#[gpui::test]
fn the_resolver_replaces_what_was_given_up_only_from_disk(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    fs::write(dir.path().join("a.txt"), "other program\n").unwrap();
    click(cx, "conflict_reload_disk");
    let mut state = (*store.snapshot()).clone();
    let paused = store.pause_worker_for_test();
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    let conflict = &mut state.repos[0].conflict_state;
    let Loadable::Ready(Some(file)) = &mut conflict.conflict_file else {
        panic!("the file is loaded")
    };
    file.base = Some("older\n".into());
    conflict.conflict_rev += 1;
    let other_base = DiffPaneInput::selected(state.into());
    cx.update(|_, app| renderer.update(app, |pane, cx| pane.apply_input(other_base, cx)));
    drop(paused);
    wait_for(cx, &view, &store, "the file is read", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
            && repo.conflict_state.conflict_file.ready().is_some()
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(!pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "other program\n");
    });
    finish(cx, &view, &store);
}

/// A save can be faster than the sides, which are asked for again then. The
/// file is not in conflict any more once it is staged.
#[gpui::test]
fn the_resolver_needs_no_sides_of_what_it_staged(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let markers = without_sides(&wait_for_full_conflict(cx, &view, &store));
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.apply_input(DiffPaneInput::selected(markers), cx);
            pick_conflict(pane, 0, MergeAction::TakeOnly(MergeSide::Local), cx);
            pane.save_worktree_resolution(REPO, "a.txt".into(), true, cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    // The status tells the store, and it is read after the save.
    let is_forgotten = |repo: &RepoState| repo.conflict_state.conflict_file_path.is_none();
    wait_for(cx, &view, &store, "the staged file", is_forgotten);
    crate::view::test_support::drain_store_worker(&view, cx);
    assert!(is_forgotten(&store.snapshot().repos[0]));
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"ours\n");
    finish(cx, &view, &store);
}

/// Which read of the file arrives between two saves.
#[derive(Clone, Copy, PartialEq)]
enum Arrives {
    /// The sides for a merge that was made from the file alone. They were read
    /// before the first save.
    OlderSides,
    /// The same file once more, also from before the first save.
    OlderFile,
    /// The same, after somebody took back everything since the file was opened.
    OlderFileOnceUndone,
    /// The sides that are asked for after the first save.
    NewerSides,
}

/// Whether the store has the sides of `a.txt`, and what the first save wrote.
fn is_read_again(repo: &RepoState) -> bool {
    let Loadable::Ready(Some(file)) = &repo.conflict_state.conflict_file else {
        return false;
    };
    file.base.is_some() && file.current.as_deref() == Some("ours\n")
}

/// What somebody types during a save is saved by the next one. Only this
/// window wrote the file meanwhile, whatever a read from before says.
fn save_twice(cx: &mut gpui::TestAppContext, mode: GitCometViewMode, arrives: Arrives) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    let before = wait_for_full_conflict(cx, &view, &store);
    let on_screen = match arrives {
        Arrives::OlderFile | Arrives::OlderFileOnceUndone => before.clone(),
        Arrives::OlderSides | Arrives::NewerSides => without_sides(&before),
    };
    let pick = |pane: &DiffRenderer, cx: &mut gpui::App| {
        pick_conflict(pane, 0, MergeAction::TakeOnly(MergeSide::Local), cx);
    };
    let is_merge_window = mode == GitCometViewMode::FocusedMergetool;
    let save = |pane: &mut DiffRenderer, cx: &mut gpui::Context<DiffRenderer>| {
        if is_merge_window {
            pane.focused_mergetool_save_and_exit(REPO, "a.txt".into(), cx);
        } else {
            pane.save_worktree_resolution(REPO, "a.txt".into(), false, cx);
        }
    };
    let exit = Arc::new(AtomicI32::new(-1));
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.view_mode = mode;
            if is_merge_window {
                pane.merge_files = Some(merge_window("a.txt", &exit, cx));
            }
            pane.apply_input(DiffPaneInput::selected(on_screen), cx);
            pick(pane, cx);
            save(pane, cx);
            type_at_end(pane, "later\n", cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    assert_eq!(closing_code(cx, &renderer), is_merge_window.then_some(0));
    let file = dir.path().join("a.txt");
    assert_eq!(fs::read(&file).unwrap(), b"ours\n");

    let undone = arrives == Arrives::OlderFileOnceUndone;
    if undone {
        cx.update(|window, app| {
            let merge = renderer.read(app).merge_view().cloned().unwrap();
            merge.update(app, |merge, cx| {
                merge.undo(window, cx);
                merge.undo(window, cx);
            });
        });
        store.dispatch(Msg::LoadConflictFile {
            repo_id: REPO,
            path: "a.txt".into(),
            mode: ConflictFileLoadMode::Full,
        });
        let saved = wait_for(cx, &view, &store, "a read after the save", is_read_again);
        // This is the text that the file had, but it has another one by now. So
        // it is unsaved work, which waits while something else is on screen.
        cx.update(|_, app| {
            renderer.update(app, |pane, cx| {
                assert!(pane.conflict_resolved_output_is_modified());
                pane.apply_input(switched(&saved), cx);
                assert_eq!(pane.unsaved_resolutions().count(), 1);
                pane.apply_input(DiffPaneInput::selected(saved), cx);
                assert_eq!(result_text(pane, cx), "base\n");
                assert!(pane.conflict_resolved_output_is_modified());
            });
        });
    }
    let arrived = if arrives == Arrives::NewerSides {
        let read = "the sides after the save";
        wait_for(cx, &view, &store, read, is_read_again)
    } else {
        let mut older = (*before).clone();
        older.repos[0].conflict_state.conflict_rev += 100;
        Arc::new(older)
    };
    cx.update(|_, app| {
        renderer.update(app, |pane, cx| {
            pane.apply_input(DiffPaneInput::selected(arrived), cx);
            let has_base = arrives != Arrives::OlderSides;
            assert_eq!(pane.merge_has_base(cx), has_base);
            if undone {
                assert_eq!(result_text(pane, cx), "base\n");
                pick(pane, cx);
            } else {
                assert_eq!(result_text(pane, cx), "ours\nlater\n");
            }
            save(pane, cx);
        });
    });
    wait_for_conflict_save(cx, &view);
    let answer = if is_merge_window { 0 } else { -1 };
    assert_eq!(exit.load(Ordering::SeqCst), answer);
    let saved = if undone { "ours\n" } else { "ours\nlater\n" };
    assert_eq!(fs::read_to_string(&file).unwrap(), saved);
    finish(cx, &view, &store);
}

#[gpui::test]
fn the_merge_window_saves_again_after_older_sides(cx: &mut gpui::TestAppContext) {
    save_twice(cx, GitCometViewMode::FocusedMergetool, Arrives::OlderSides);
}

#[gpui::test]
fn the_merge_window_saves_again_after_an_older_read(cx: &mut gpui::TestAppContext) {
    save_twice(cx, GitCometViewMode::FocusedMergetool, Arrives::OlderFile);
}

#[gpui::test]
fn the_merge_window_saves_again_after_an_undo_and_an_older_read(cx: &mut gpui::TestAppContext) {
    let arrives = Arrives::OlderFileOnceUndone;
    save_twice(cx, GitCometViewMode::FocusedMergetool, arrives);
}

#[gpui::test]
fn the_merge_window_gets_its_sides_after_a_save_that_was_faster(cx: &mut gpui::TestAppContext) {
    save_twice(cx, GitCometViewMode::FocusedMergetool, Arrives::NewerSides);
}

#[gpui::test]
fn the_resolver_gets_its_sides_after_a_save_that_was_faster(cx: &mut gpui::TestAppContext) {
    save_twice(cx, GitCometViewMode::Normal, Arrives::NewerSides);
}

#[gpui::test]
fn the_resolver_can_retry_a_failed_reload_without_losing_edits(cx: &mut gpui::TestAppContext) {
    let (dir, store, view, renderer, cx) = open_text_resolver(cx);
    pick_ours(cx, &renderer, &view, &store);
    cx.update(|_, app| renderer.update(app, |pane, cx| pane.set_save_text_format(LATIN, cx)));
    let path = dir.path().join("a.txt");
    draw_and_drain_test_window(cx);
    click(cx, "conflict_reload_disk");
    assert!(cx.has_pending_prompt());
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    wait_for(cx, &view, &store, "read error", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
            && matches!(repo.conflict_state.conflict_file, Loadable::Error(_))
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "ours\n");
        assert_eq!(pane.conflict_resolver.output_save_format, Some(LATIN));
        assert!(pane.conflict_resolver.refresh_deferred);
        assert!(pane.can_reload_resolution());
    });
    fs::remove_dir(&path).unwrap();
    fs::write(&path, "recovered\n").unwrap();
    click(cx, "conflict_reload_disk");
    cx.simulate_prompt_answer("Reload");
    cx.run_until_parked();
    wait_for(cx, &view, &store, "disk read recovered", |repo| {
        repo.conflict_state.confirmed_reload().is_some()
            && repo.conflict_state.conflict_file.ready().is_some()
    });
    cx.update(|_, app| {
        let pane = renderer.read(app);
        assert!(!pane.conflict_resolved_output_is_modified());
        assert_eq!(result_text(pane, app), "recovered\n");
    });
    finish(cx, &view, &store);
}

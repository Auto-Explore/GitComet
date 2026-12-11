//! GPU captures of the changed-word washes (#870) in the split diff and in the
//! merge tool's three-way columns, for looking at rather than asserting.

use super::*;

const SQL_OLD: &str = "\
SELECT NP.national_significant_number
FROM dbo.NumberPlan AS NP
  INNER JOIN
  (
    dbo.MobileOperators AS MO
    INNER JOIN dbo.MobileOperatorGroups AS MOG ON MO.fk_GroupID = MOG.pk_GroupID
    INNER JOIN dbo.MobileOperatorCountries ON pk_CountryID = MOG.fk_CountryID
  ) ON MO.MNC = NP.mobile_network_code
    AND MO.MCC = NP.mobile_country_code
    AND [country_code] = CountryCode
WHERE national_significant_number IS NOT NULL
";

const SQL_NEW: &str = "\
SELECT NP.national_significant_number
FROM dbo.NumberPlan AS NP
  INNER JOIN
  (
    dbo.MobileOperators AS MO
    INNER JOIN dbo.MobileOperatorGroups AS MOG ON MO.fk_GroupID = MOG.pk_GroupID
    INNER JOIN dbo.MobileOperatorCountries AS MOC ON MOC.pk_CountryID = MOG.fk_CountryID
  ) ON MO.MNC = NP.mobile_network_code
    AND MO.MCC = NP.mobile_country_code
    AND NP.country_code = MOC.CountryCode
WHERE national_significant_number IS NOT NULL
";

const SQL_PATCH: &str = "\
diff --git a/query.sql b/query.sql
--- a/query.sql
+++ b/query.sql
@@ -4,8 +4,8 @@ FROM dbo.NumberPlan AS NP
   (
     dbo.MobileOperators AS MO
     INNER JOIN dbo.MobileOperatorGroups AS MOG ON MO.fk_GroupID = MOG.pk_GroupID
-    INNER JOIN dbo.MobileOperatorCountries ON pk_CountryID = MOG.fk_CountryID
+    INNER JOIN dbo.MobileOperatorCountries AS MOC ON MOC.pk_CountryID = MOG.fk_CountryID
   ) ON MO.MNC = NP.mobile_network_code
     AND MO.MCC = NP.mobile_country_code
-    AND [country_code] = CountryCode
+    AND NP.country_code = MOC.CountryCode
 WHERE national_significant_number IS NOT NULL
";

const SQL_THEIRS: &str = "\
SELECT NP.national_significant_number
FROM dbo.NumberPlan AS NP
  INNER JOIN
  (
    dbo.MobileOperators AS MO
    INNER JOIN dbo.MobileOperatorGroups AS MOG ON MO.fk_GroupID = MOG.pk_GroupID
    INNER JOIN dbo.MobileOperatorCountries AS C ON C.pk_CountryID = MOG.fk_CountryID
  ) ON MO.MNC = NP.mobile_network_code
    AND MO.MCC = NP.mobile_country_code
    AND [country_code] = CountryCode
WHERE national_significant_number IS NOT NULL
";

const SQL_CONFLICTED: &str = "\
SELECT NP.national_significant_number
FROM dbo.NumberPlan AS NP
  INNER JOIN
  (
    dbo.MobileOperators AS MO
    INNER JOIN dbo.MobileOperatorGroups AS MOG ON MO.fk_GroupID = MOG.pk_GroupID
<<<<<<< ours
    INNER JOIN dbo.MobileOperatorCountries AS MOC ON MOC.pk_CountryID = MOG.fk_CountryID
=======
    INNER JOIN dbo.MobileOperatorCountries AS C ON C.pk_CountryID = MOG.fk_CountryID
>>>>>>> theirs
  ) ON MO.MNC = NP.mobile_network_code
    AND MO.MCC = NP.mobile_country_code
    AND [country_code] = CountryCode
WHERE national_significant_number IS NOT NULL
";

const CAPTURE_ROUNDS: usize = 50;

#[cfg(target_os = "linux")]
fn capture(
    cx: &mut gpui::HeadlessAppContext,
    handle: gpui::WindowHandle<super::super::super::GitCometView>,
    path: &std::path::Path,
) {
    cx.run_until_parked();
    cx.update_window(handle.into(), |_, window, app| {
        window.refresh();
        let _ = window.draw(app);
    })
    .unwrap();
    cx.capture_screenshot(handle.into())
        .unwrap()
        .save(path)
        .unwrap();
}

#[cfg(target_os = "linux")]
fn wait_for_pane(
    cx: &mut gpui::HeadlessAppContext,
    handle: gpui::WindowHandle<super::super::super::GitCometView>,
    what: &str,
    ready: impl Fn(&DiffRenderer) -> bool,
) {
    for _ in 0..CAPTURE_ROUNDS {
        cx.run_until_parked();
        cx.update_window(handle.into(), |_, window, app| {
            let _ = window.draw(app);
        })
        .unwrap();
        let done = handle
            .read_with(cx, |view, app| ready(view.diff_renderer.read(app)))
            .unwrap();
        if done {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

#[test]
#[cfg(target_os = "linux")]
#[ignore = "renders diff word washes using the native text backend and a GPU"]
fn diff_word_wash_visual_capture() {
    use gitcomet_core::conflict_session::{ConflictPayload, ConflictSession};

    let directory =
        PathBuf::from(std::env::var_os("GITCOMET_DIFF_UI_CAPTURE_DIR").expect("capture directory"));
    std::fs::create_dir_all(&directory).unwrap();
    let workdir =
        std::env::temp_dir().join(format!("gitcomet_word_wash_capture_{}", std::process::id()));
    std::fs::create_dir_all(&workdir).unwrap();

    let text_system = gpui_platform::current_platform(true).text_system();
    let mut cx = gpui::HeadlessAppContext::with_platform(
        text_system,
        Arc::new(crate::assets::GitCometAssets::default()),
        || {
            Some(Box::new(
                gpui_wgpu::WgpuHeadlessRenderer::new().expect("headless GPU renderer"),
            ))
        },
    );
    let (store, events) = AppStore::new_test(Arc::new(TestBackend));
    let handle = cx
        .open_window(gpui::size(px(2200.0), px(420.0)), |window, app| {
            app.new(|cx| {
                super::super::super::GitCometView::new(store.clone(), events, None, window, cx)
            })
        })
        .unwrap();
    let themes = [
        ("gitcomet-light", AppTheme::gitcomet_light()),
        ("sunset-veil", AppTheme::from_key("sunset_veil").unwrap()),
        (
            "eldritch-dusk",
            AppTheme::from_key("eldritch_dusk").unwrap(),
        ),
        ("gitcomet-dark", AppTheme::gitcomet_dark()),
    ];

    let diff_repo = gitcomet_state::model::RepoId(935);
    let target = gitcomet_core::domain::DiffTarget::commit(
        gitcomet_core::domain::CommitId("deadbeef".into()),
        PathBuf::from("query.sql"),
    );
    let mut repo = opening_repo_state(diff_repo, &workdir);
    repo.diff_state.diff_target = Some(target.clone());
    repo.diff_state.diff_state_rev = 1;
    repo.diff_state.diff_rev = 1;
    repo.diff_state.diff = gitcomet_state::model::Loadable::Ready(Arc::new(
        gitcomet_core::domain::Diff::from_unified(target.clone(), SQL_PATCH),
    ));
    repo.diff_state.diff_file_rev = 1;
    repo.diff_state.diff_file = gitcomet_state::model::Loadable::Ready(Some(Arc::new(
        gitcomet_core::domain::FileDiffText::new(
            PathBuf::from("query.sql"),
            Some(SQL_OLD.to_string()),
            Some(SQL_NEW.to_string()),
        ),
    )));
    let state = app_state_with_repo(repo, diff_repo);
    handle
        .update(&mut cx, |view, _, cx| {
            push_test_state(view, state, cx);
            view.diff_renderer.update(cx, |pane, cx| {
                pane.diff_view = DiffViewMode::Split;
                cx.notify();
            });
        })
        .unwrap();
    wait_for_pane(&mut cx, handle, "the SQL diff rows", |pane| {
        pane.file_diff_cache_target == Some(target.clone()) && pane.diff_visible_len() > 0
    });
    let first_change = handle
        .read_with(&cx, |view, app| {
            let pane = view.diff_renderer.read(app);
            (0..pane.diff_visible_len()).find(|&ix| {
                pane.diff_mapped_ix_for_visible_ix(ix).is_some_and(|row| {
                    pane.file_diff_split_visual_kind(row)
                        == gitcomet_core::file_diff::FileDiffRowKind::Modify
                })
            })
        })
        .unwrap()
        .expect("a modified row");
    for (name, theme) in themes {
        for (state_name, selected) in [("plain", None), ("selected", Some(first_change))] {
            handle
                .update(&mut cx, |view, _, cx| {
                    view.set_theme(theme, cx);
                    view.diff_renderer.update(cx, |pane, cx| {
                        pane.diff_selection_anchor = selected;
                        pane.diff_selection_range = selected.map(|ix| (ix, ix));
                        pane.clear_diff_text_style_caches();
                        cx.notify();
                    });
                })
                .unwrap();
            capture(
                &mut cx,
                handle,
                &directory.join(format!("diff-{name}-{state_name}.png")),
            );
        }
    }

    let conflict_repo = gitcomet_state::model::RepoId(936);
    let file_rel = PathBuf::from("query.sql");
    let mut repo = opening_repo_state(conflict_repo, &workdir);
    set_test_conflict_status(
        &mut repo,
        file_rel.clone(),
        gitcomet_core::domain::DiffArea::Unstaged,
    );
    set_test_conflict_file(
        &mut repo,
        file_rel.clone(),
        SQL_OLD,
        SQL_NEW,
        SQL_THEIRS,
        SQL_CONFLICTED,
    );
    repo.conflict_state.conflict_session = Some(ConflictSession::from_merged_text(
        file_rel.clone(),
        gitcomet_core::domain::FileConflictKind::BothModified,
        ConflictPayload::Text(SQL_OLD.into()),
        ConflictPayload::Text(SQL_NEW.into()),
        ConflictPayload::Text(SQL_THEIRS.into()),
        SQL_CONFLICTED,
    ));
    let state = app_state_with_repo(repo, conflict_repo);
    handle
        .update(&mut cx, |view, _, cx| push_test_state(view, state, cx))
        .unwrap();
    wait_for_pane(&mut cx, handle, "the merge tool", |pane| {
        pane.conflict_resolver.path.as_ref() == Some(&file_rel)
    });
    handle
        .update(&mut cx, |view, _, cx| {
            view.diff_renderer.update(cx, |pane, cx| {
                pane.conflict_resolver_set_view_mode(ConflictResolverViewMode::ThreeWay, cx);
            });
        })
        .unwrap();
    for (name, theme) in themes {
        handle
            .update(&mut cx, |view, _, cx| view.set_theme(theme, cx))
            .unwrap();
        capture(
            &mut cx,
            handle,
            &directory.join(format!("three-way-{name}.png")),
        );
    }
    let _ = std::fs::remove_dir_all(&workdir);
}

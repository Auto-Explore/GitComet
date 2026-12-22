use super::*;
use gitcomet_core::git_flow::config::{FlowConfig, MergeStrategy};
use gitcomet_core::git_flow::settings::FlowPreset;
use gitcomet_state::store::repository_settings::GitFlowSettingsChange;
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn repository(
    branch: &str,
) -> (
    tempfile::TempDir,
    RepositorySettings,
    RepositorySettingsTarget,
) {
    let (dir, settings, target) = fixture();
    git(
        dir.path(),
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    );
    git(
        dir.path(),
        &["commit", "-q", "--allow-empty", "-m", "initial"],
    );
    (dir, settings, target)
}

fn configure(settings: &RepositorySettings, target: &RepositorySettingsTarget, config: FlowConfig) {
    let before = settings.load_git_flow(target).unwrap();
    settings
        .save_git_flow(target, &before, GitFlowSettingsChange::Save(config))
        .unwrap();
}

fn open_editor(
    settings: RepositorySettings,
    target: RepositorySettingsTarget,
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::WindowHandle<RepositoryWindow>,
    gpui::VisualTestContext,
) {
    cx.update(|app| {
        crate::app::bind_text_input_keys_for_test(app);
        show_section(settings, target, true, RepositorySection::GitFlow, app);
    });
    let handle = cx.update(|app| windows(app)[0]);
    let mut editor = gpui::VisualTestContext::from_window(*handle.deref(), cx);
    editor.update(|window, _| window.activate());
    editor.simulate_resize(super::super::super::settings_window_default_size_for_percent(100));
    editor.run_until_parked();
    redraw(&mut editor);
    (handle, editor)
}

fn click(editor: &mut gpui::VisualTestContext, selector: &'static str) {
    click_with(editor, selector, gpui::Modifiers::default());
    editor.run_until_parked();
    redraw(editor);
}

/// Opens the Presets menu and picks the entry, which closes it.
fn choose_preset(editor: &mut gpui::VisualTestContext, entry: &'static str) {
    click(editor, "git_flow_presets");
    click(editor, entry);
    assert!(editor.debug_bounds("git_flow_presets_list").is_none());
}

fn config(
    handle: gpui::WindowHandle<RepositoryWindow>,
    cx: &mut gpui::TestAppContext,
) -> FlowConfig {
    handle
        .read_with(cx, |view, app| view.git_flow.form().unwrap().config(app))
        .unwrap()
}

#[gpui::test]
fn setup_uses_the_production_branch_and_keeps_drafts_between_sections(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, settings, target) = repository("master");
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    assert_eq!(config(handle, cx), FlowPreset::Classic.config("master"));
    click(&mut editor, "git_flow_presets");
    assert!(editor.debug_bounds("git_flow_presets_classic").is_some());
    assert!(editor.debug_bounds("git_flow_presets_shared").is_none());
    click(&mut editor, "git_flow_presets");
    assert!(editor.debug_bounds("git_flow_presets_list").is_none());
    assert!(editor.debug_bounds("git_flow_creations").is_some());
    assert!(editor.debug_bounds("git_flow_errors").is_none());
    assert!(!handle.read_with(cx, |view, app| view.dirty(app)).unwrap());
    choose_preset(&mut editor, "git_flow_presets_github");
    click(&mut editor, "settings_window_nav_general");
    assert!(editor.debug_bounds("repository_name_input").is_some());
    assert!(handle.read_with(cx, |view, app| view.dirty(app)).unwrap());
    click(&mut editor, "settings_window_nav_git_flow");
    assert_eq!(config(handle, cx), FlowPreset::GitHubFlow.config("master"));
    choose_preset(&mut editor, "git_flow_presets_classic");
    click(&mut editor, "git_flow_setup_submit");
    assert!(editor.debug_bounds("git_flow_settings_submit").is_some());
    assert!(editor.debug_bounds("git_flow_setup_submit").is_none());
    assert_eq!(
        git(dir.path(), &["config", "--local", "gitflow.branch.master"]),
        "master"
    );
    assert_eq!(
        git(dir.path(), &["config", "--local", "gitflow.prefix.feature"]),
        "feature/"
    );
    assert_eq!(
        git(dir.path(), &["rev-parse", "develop"]),
        git(dir.path(), &["rev-parse", "master"])
    );
    assert!(!handle.read_with(cx, |view, app| view.dirty(app)).unwrap());
    assert!(
        settings
            .load_git_flow(&target)
            .unwrap()
            .snapshot
            .config
            .is_some()
    );
}

#[gpui::test]
fn invalid_prefixes_block_setup_and_stay_marked_until_corrected(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = repository("main");
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    let prefix = handle
        .read_with(cx, |view, _| {
            view.git_flow.form().unwrap().topics[0].prefix.clone()
        })
        .unwrap();
    let mut change = |text: &'static str, editor: &mut gpui::VisualTestContext| {
        prefix.update(cx, |input, cx| input.set_text(text, cx));
        editor.run_until_parked();
        redraw(editor);
        handle
            .read_with(cx, |view, app| {
                view.git_flow
                    .form()
                    .unwrap()
                    .topics
                    .iter()
                    .filter(|row| row.prefix.read(app).is_invalid())
                    .count()
            })
            .unwrap()
    };
    assert_eq!(change("", &mut editor), 1);
    assert!(editor.debug_bounds("git_flow_errors").is_some());
    click(&mut editor, "git_flow_setup_submit");
    assert!(
        settings
            .load_git_flow(&target)
            .unwrap()
            .snapshot
            .config
            .is_none()
    );
    assert_eq!(change("release/", &mut editor), 2);
    assert_eq!(change("feat/", &mut editor), 0);
    assert!(editor.debug_bounds("git_flow_errors").is_none());
    handle
        .update(cx, |view, window, cx| view.request_close(false, window, cx))
        .unwrap();
    editor.run_until_parked();
    assert!(cx.has_pending_prompt());
}

#[gpui::test]
fn editing_the_strategy_preserves_both_never_values_on_the_base(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = repository("main");
    let mut saved = FlowPreset::Classic.config("main");
    let base = saved
        .bases
        .iter_mut()
        .find(|row| row.parent.is_some())
        .unwrap();
    base.upstream_strategy = MergeStrategy::None;
    base.downstream_strategy = MergeStrategy::None;
    configure(&settings, &target, saved);
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[0].key)
        .unwrap();
    click(&mut editor, format!("git_flow_type_merge_{key}").leak());
    for method in ["merge", "rebase", "squash", "none"] {
        assert!(
            editor
                .debug_bounds(format!("git_flow_type_merge_{key}_{method}").leak())
                .is_some(),
            "{method}"
        );
    }
    click(
        &mut editor,
        format!("git_flow_type_merge_{key}_squash").leak(),
    );
    assert!(
        editor
            .debug_bounds(format!("git_flow_type_merge_{key}_list").leak())
            .is_none()
    );
    let edited = config(handle, cx);
    assert_eq!(edited.topics[0].upstream_strategy, MergeStrategy::Squash);
    click(&mut editor, "git_flow_settings_submit");
    let result = settings
        .load_git_flow(&target)
        .unwrap()
        .snapshot
        .config
        .unwrap();
    let base = result
        .bases
        .iter()
        .find(|row| row.parent.is_some())
        .unwrap();
    assert_eq!(base.upstream_strategy, MergeStrategy::None);
    assert_eq!(base.downstream_strategy, MergeStrategy::None);
    assert_eq!(
        result
            .topics
            .iter()
            .find(|topic| topic.id == edited.topics[0].id)
            .unwrap()
            .upstream_strategy,
        MergeStrategy::Squash
    );
}

#[gpui::test]
fn the_tag_checkbox_shows_the_prefix_field_until_the_type_never_finishes(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    let (handle, mut editor) = open_editor(settings, target, cx);
    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[0].key)
        .unwrap();
    let tag: &'static str = format!("git_flow_type_tag_{key}").leak();
    let prefix: &'static str = format!("git_flow_type_tag_prefix_{key}").leak();
    assert!(!config(handle, cx).topics[0].tag);
    assert!(editor.debug_bounds(prefix).is_none());

    click(&mut editor, tag);
    assert!(config(handle, cx).topics[0].tag);
    assert!(editor.debug_bounds(prefix).is_some());

    click(&mut editor, format!("git_flow_type_merge_{key}").leak());
    click(
        &mut editor,
        format!("git_flow_type_merge_{key}_none").leak(),
    );
    assert!(editor.debug_bounds(prefix).is_none());
    click(&mut editor, tag);
    assert!(
        config(handle, cx).topics[0].tag,
        "a disabled checkbox keeps the stored value"
    );
}

#[gpui::test]
fn settings_offer_to_repair_disagreeing_avh_keys(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    git(dir.path(), &["config", "gitflow.prefix.feature", "wrong/"]);
    let (_handle, mut editor) = open_editor(settings, target, cx);
    assert!(editor.debug_bounds("git_flow_problems").is_some());
    click(&mut editor, "git_flow_make_match");
    assert_eq!(
        git(dir.path(), &["config", "gitflow.prefix.feature"]),
        "feature/"
    );
    assert!(editor.debug_bounds("git_flow_make_match").is_none());
}

fn team_file(dir: &Path) {
    std::fs::write(
        dir.join(".gitflow"),
        r#"[gitflow]
    version = 1.0
    origin = upstream
[gitflow "branch.main"]
    type = base
[gitflow "branch.feature"]
    type = topic
    parent = main
    prefix = feat/
[gitflow "path"]
    hooks = .githooks
"#,
    )
    .unwrap();
}

#[gpui::test]
fn the_team_preset_uses_the_shared_remote_and_leaves_hook_paths_out(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = repository("main");
    team_file(dir.path());
    let (handle, mut editor) = open_editor(settings, target, cx);
    click(&mut editor, "git_flow_presets");
    assert!(
        editor
            .debug_bounds("git_flow_presets_shared")
            .unwrap()
            .top()
            < editor
                .debug_bounds("git_flow_presets_classic")
                .unwrap()
                .top()
    );
    click(&mut editor, "git_flow_presets");
    assert_eq!(config(handle, cx).topics[0].prefix, "feat/");
    choose_preset(&mut editor, "git_flow_presets_classic");
    choose_preset(&mut editor, "git_flow_presets_shared");
    click(&mut editor, "git_flow_setup_submit");
    assert_eq!(git(dir.path(), &["config", "gitflow.origin"]), "upstream");
    assert!(!git(dir.path(), &["config", "--local", "--list"]).contains("gitflow.path.hooks"));
}

#[gpui::test]
fn an_unreadable_team_file_keeps_local_setup_available_without_offering_export(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, settings, target) = repository("main");
    let path = dir.path().join(".gitflow");
    let broken = "[gitflow \"branch.main\"\n type = base\n";
    std::fs::write(&path, broken).unwrap();
    let (_handle, mut editor) = open_editor(settings, target, cx);
    assert!(editor.debug_bounds("git_flow_problems").is_some());
    click(&mut editor, "git_flow_setup_submit");
    assert!(editor.debug_bounds("git_flow_settings_submit").is_some());
    assert!(editor.debug_bounds("git_flow_problems").is_some());
    assert!(editor.debug_bounds("git_flow_save_shared").is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), broken);
}

#[gpui::test]
fn use_team_settings_replaces_the_editor_and_requires_explicit_path_trust(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    team_file(dir.path());
    let (handle, mut editor) = open_editor(settings, target, cx);
    assert!(editor.debug_bounds("git_flow_shared_differences").is_some());
    assert!(editor.debug_bounds("git_flow_trust").is_some());
    click(&mut editor, "git_flow_use_shared");
    assert_eq!(config(handle, cx).topics.len(), 1);
    assert_eq!(config(handle, cx).topics[0].prefix, "feat/");
    assert!(!git(dir.path(), &["config", "--local", "--list"]).contains("gitflow.path.hooks"));
    click(&mut editor, "git_flow_trust_paths");
    click(&mut editor, "git_flow_use_shared");
    assert_eq!(
        git(dir.path(), &["config", "gitflow.path.hooks"]),
        ".githooks"
    );
    assert_eq!(
        git(dir.path(), &["config", "gitflow.shared.trusthooks"]),
        "true"
    );
    assert!(editor.debug_bounds("git_flow_use_shared").is_none());
    assert!(editor.debug_bounds("git_flow_trust").is_none());
    click(&mut editor, "git_flow_save_shared");
    assert!(
        std::fs::read_to_string(dir.path().join(".gitflow"))
            .unwrap()
            .contains("feat/")
    );
}

#[gpui::test]
fn the_git_flow_shortcut_reuses_the_editor_and_clears_an_unrelated_search(
    cx: &mut gpui::TestAppContext,
) {
    use crate::view::settings_window::SettingsDestination;
    let (_dir, settings, target) = repository("main");
    cx.update(|app| {
        crate::app::install_app_shortcuts_for_test(app, Arc::new(gitcomet_git_gix::GixBackend));
        show(settings, target.clone(), app);
    });
    let handle = cx.update(|app| windows(app)[0]);
    handle
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("Draft", cx));
            view.search_input
                .update(cx, |input, cx| input.set_text("name", cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|app| SettingsDestination::GitFlow(target.workdir).open(*handle.deref(), app));
    cx.run_until_parked();
    assert_eq!(cx.update(|app| windows(app).len()), 1);
    handle
        .read_with(cx, |view, app| {
            assert_eq!(view.section, RepositorySection::GitFlow);
            assert!(view.search_input.read(app).text().is_empty());
            assert_eq!(view.input.read(app).text(), "Draft");
            assert!(view.git_flow.form().is_some());
        })
        .unwrap();
}

#[gpui::test]
fn a_branch_type_is_one_line_under_a_header_until_the_window_is_narrow(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    let (handle, mut editor) = open_editor(settings, target, cx);
    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[0].key)
        .unwrap();
    let method: &'static str = format!("git_flow_type_merge_{key}").leak();
    let worktree: &'static str = format!("git_flow_type_worktree_{key}").leak();

    editor.simulate_resize(size(px(1400.), px(2000.)));
    redraw(&mut editor);
    let card = editor.debug_bounds("repository_git_flow").unwrap();
    let expected =
        editor.update(|window, _| crate::view::settings_window::layout::card_width(window, 100));
    assert_eq!(card.size.width, expected);
    let pane = editor.debug_bounds("settings_window_scroll").unwrap();
    assert_eq!(card.size.width, px(1040.), "the column stops growing");
    assert_eq!(
        card.left() - pane.left(),
        pane.right() - card.right(),
        "and is centred in its pane"
    );
    assert!(editor.debug_bounds("git_flow_types_header_0").is_some());
    let method_bounds = editor.debug_bounds(method).unwrap();
    let worktree_bounds = editor.debug_bounds(worktree).unwrap();
    assert!(
        worktree_bounds.center().y > method_bounds.top()
            && worktree_bounds.center().y < method_bounds.bottom(),
        "{worktree_bounds:?} beside {method_bounds:?}"
    );

    editor.simulate_resize(size(px(MIN_WIDTH), px(2000.)));
    redraw(&mut editor);
    assert!(editor.debug_bounds("git_flow_types_header_0").is_none());
    assert!(
        editor.debug_bounds(worktree).unwrap().top()
            > editor.debug_bounds(method).unwrap().bottom()
    );
}

#[gpui::test]
fn the_summary_line_describes_the_type_row_holding_focus(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    let (handle, mut editor) = open_editor(settings, target, cx);
    let summarized = |editor: &mut gpui::VisualTestContext| {
        handle
            .update(editor, |view, window, cx| {
                view.git_flow.form().unwrap().summarized_topic(window, cx)
            })
            .unwrap()
    };
    assert!(editor.debug_bounds("git_flow_types_note").is_some());
    assert_eq!(summarized(&mut editor), 0);

    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[2].key)
        .unwrap();
    click(&mut editor, format!("git_flow_type_worktree_{key}").leak());
    assert_eq!(summarized(&mut editor), 2);
    assert!(editor.debug_bounds("git_flow_types_note").is_some());
}

#[gpui::test]
fn the_narrow_editor_keeps_branch_controls_inside_the_content_pane(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = repository("main");
    let (handle, mut editor) = open_editor(settings, target, cx);
    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[0].key)
        .unwrap();
    for width in [1120., MIN_WIDTH] {
        editor.simulate_resize(size(px(width), px(2000.)));
        redraw(&mut editor);
        let pane = editor.debug_bounds("settings_window_content_pane").unwrap();
        for selector in [
            "git_flow_setup_submit",
            "git_flow_presets",
            "git_flow_add_base",
            "git_flow_add_type",
            "git_flow_base_remove_1",
            "git_flow_base_auto_update_2",
            format!("git_flow_type_merge_{key}").leak(),
            format!("git_flow_type_tag_{key}").leak(),
            format!("git_flow_type_worktree_{key}").leak(),
            format!("git_flow_type_remove_{key}").leak(),
        ] {
            let item = editor
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} missing at {width}"));
            assert!(
                item.left() >= pane.left()
                    && item.right() <= pane.right()
                    && item.size.width >= px(16.)
                    && item.size.height >= px(16.),
                "{selector} at {width} is {item:?} inside {pane:?}"
            );
        }
    }
}

#[gpui::test]
fn a_concurrent_edit_keeps_the_draft_until_the_user_reverts_it(cx: &mut gpui::TestAppContext) {
    let (_dir, settings, target) = repository("main");
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    choose_preset(&mut editor, "git_flow_presets_github");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    click(&mut editor, "git_flow_setup_submit");
    assert!(editor.debug_bounds("git_flow_save_failed").is_some());
    assert_eq!(config(handle, cx), FlowPreset::GitHubFlow.config("main"));
    click(&mut editor, "git_flow_reload");
    assert!(editor.debug_bounds("git_flow_settings_submit").is_some());
    assert_eq!(config(handle, cx).bases.len(), 2);
    assert!(!handle.read_with(cx, |view, app| view.dirty(app)).unwrap());
}

#[gpui::test]
fn existing_setups_can_preview_a_preset_before_replacing_the_branch_definitions(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    assert!(editor.debug_bounds("git_flow_presets_github").is_none());
    choose_preset(&mut editor, "git_flow_presets_github");
    assert_eq!(config(handle, cx).topics.len(), 1);
    editor.simulate_resize(size(px(MIN_WIDTH), px(MIN_HEIGHT)));
    redraw(&mut editor);
    let pane = editor.debug_bounds("settings_window_content_pane").unwrap();
    for selector in [
        "git_flow_shared_summary",
        "git_flow_save_shared",
        "git_flow_presets",
        "git_flow_reload",
        "git_flow_settings_submit",
    ] {
        let control = editor.debug_bounds(selector).unwrap();
        assert!(
            control.left() >= pane.left() && control.right() <= pane.right(),
            "{selector} at {control:?} extends outside {pane:?}"
        );
    }
    assert_eq!(
        settings
            .load_git_flow(&target)
            .unwrap()
            .snapshot
            .config
            .unwrap()
            .bases
            .len(),
        2
    );
    click(&mut editor, "git_flow_reload");
    assert_eq!(config(handle, cx).bases.len(), 2);
    choose_preset(&mut editor, "git_flow_presets_github");
    click(&mut editor, "git_flow_settings_submit");
    assert_eq!(
        settings
            .load_git_flow(&target)
            .unwrap()
            .snapshot
            .config
            .unwrap()
            .bases
            .len(),
        1
    );
}

#[gpui::test]
fn clicking_outside_the_finish_method_list_dismisses_it_without_changing_the_method(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, settings, target) = repository("main");
    let (handle, mut editor) = open_editor(settings, target, cx);
    let key = handle
        .read_with(cx, |view, _| view.git_flow.form().unwrap().topics[0].key)
        .unwrap();
    let button: &'static str = format!("git_flow_type_merge_{key}").leak();
    let list: &'static str = format!("git_flow_type_merge_{key}_list").leak();
    click(&mut editor, button);
    assert!(editor.debug_bounds(list).is_some());
    click(&mut editor, "settings_window_nav_search");
    assert!(editor.debug_bounds(list).is_none());
    click(&mut editor, button);
    click(&mut editor, button);
    assert!(editor.debug_bounds(list).is_none());
    click(&mut editor, button);
    editor.simulate_keystrokes("escape");
    editor.run_until_parked();
    redraw(&mut editor);
    assert!(editor.debug_bounds(list).is_none());
    assert_eq!(
        config(handle, cx).topics[0].upstream_strategy,
        MergeStrategy::Merge
    );
}

#[test]
fn search_accepts_the_shortcut_label_and_common_spellings() {
    for query in [
        "git flow settings",
        "set up git flow",
        "git-flow",
        ".gitflow",
        "branch prefix",
    ] {
        assert!(RepositorySection::GitFlow.matches(query), "{query}");
        assert!(!RepositorySection::General.matches(query));
    }
}

#[gpui::test]
fn enter_in_a_field_saves_changes_and_skips_an_unchanged_configuration(
    cx: &mut gpui::TestAppContext,
) {
    let (dir, settings, target) = repository("main");
    configure(&settings, &target, FlowPreset::Classic.config("main"));
    let (handle, mut editor) = open_editor(settings, target, cx);
    for changed in [false, true] {
        handle
            .update(cx, |view, window, cx| {
                let input = &view.git_flow.form().unwrap().topics[0].prefix;
                if changed {
                    input.update(cx, |input, cx| input.set_text("first/", cx));
                }
                window.focus(&input.read(cx).focus_handle(), cx);
            })
            .unwrap();
        editor.simulate_keystrokes("enter");
        editor.run_until_parked();
        redraw(&mut editor);
        assert_eq!(editor.debug_bounds("git_flow_saved").is_some(), changed);
    }
    assert!(git(dir.path(), &["config", "--local", "--list"]).contains("prefix=first/"));
}

#[gpui::test]
fn a_linked_worktree_shortcut_cannot_redirect_a_git_flow_draft(cx: &mut gpui::TestAppContext) {
    let (dir, settings, target) = repository("main");
    git(dir.path(), &["worktree", "add", "--detach", "-q", "linked"]);
    let linked = settings
        .lookup()
        .resolve(&dir.path().join("linked"))
        .unwrap();
    let (handle, mut editor) = open_editor(settings.clone(), target.clone(), cx);
    choose_preset(&mut editor, "git_flow_presets_github");
    cx.update(|app| {
        show_section(
            settings.clone(),
            linked.clone(),
            true,
            RepositorySection::GitFlow,
            app,
        )
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());
    cx.simulate_prompt_answer("OK");
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.target.workdir.clone())
            .unwrap(),
        target.workdir
    );
    assert_eq!(config(handle, cx), FlowPreset::GitHubFlow.config("main"));
    click(&mut editor, "git_flow_reload");
    team_file(&linked.workdir);
    cx.update(|app| {
        show_section(
            settings,
            linked.clone(),
            true,
            RepositorySection::GitFlow,
            app,
        )
    });
    cx.run_until_parked();
    assert_eq!(
        handle
            .read_with(cx, |view, _| view.target.workdir.clone())
            .unwrap(),
        linked.workdir
    );
    assert_eq!(config(handle, cx).topics[0].prefix, "feat/");
}

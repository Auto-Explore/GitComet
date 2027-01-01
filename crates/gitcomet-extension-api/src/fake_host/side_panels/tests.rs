use super::super::{FakeWindowHost, HostRequest};
use crate::{
    ExtensionId, HostError, SidePanelOwner, SidePanelPlacement, SidePanelRequest, ViewTarget,
};
use gitcomet_core::domain::{DiffArea, DiffTarget};
use gitcomet_state::msg::Msg;
use gpui::{App, Empty, WindowId, context::AppContextEntity};

#[gpui::test]
fn a_panel_owns_its_view_until_it_or_the_window_closes(cx: &mut gpui::TestAppContext) {
    let window = cx.add_window(|_, _| Empty);
    let fake = FakeWindowHost::new(window.window_id());
    let host = fake.host();
    let repo = fake.open_repository("repo");
    let open = |cx: &mut App| {
        let view = cx.new(|cx| {
            let host = host.clone();
            cx.on_release(move |_, _| drop(host)).detach();
            Empty
        });
        let weak = view.downgrade();
        let request = SidePanelRequest::new(
            ExtensionId::new("example.side")
                .unwrap()
                .contribution("notes")
                .unwrap(),
            SidePanelOwner::View(ViewTarget::History),
            SidePanelPlacement::LeftEdge,
            view.into(),
        );
        (host.open_side_panel(&repo, request, cx).unwrap(), weak)
    };
    let (panel, view) = cx.update(open);
    cx.run_until_parked();
    assert!(view.upgrade().is_some());
    cx.update(|cx| panel.close(cx));
    cx.run_until_parked();
    assert!(view.upgrade().is_none());

    let (panel, view) = cx.update(open);
    cx.run_until_parked();
    assert!(view.upgrade().is_some());
    window
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert!(view.upgrade().is_none());
    assert_eq!(cx.update(|cx| panel.placement(cx)), None);
}

#[gpui::test]
fn panels_can_share_a_side_and_keep_independent_preferences_after_close(
    cx: &mut gpui::TestAppContext,
) {
    let fake = FakeWindowHost::new(WindowId::from(1));
    let host = fake.host();
    let repo = fake.open_repository("repo");
    let extension = ExtensionId::new("example.side").unwrap();
    let feature = extension.contribution("notes").unwrap();
    let second = extension.contribution("review").unwrap();
    let right = SidePanelPlacement::RightEdge;
    let left = SidePanelPlacement::SplitLeft;
    cx.update(|cx| {
        let request = |feature, cx: &mut App| {
            SidePanelRequest::new(
                feature,
                SidePanelOwner::View(ViewTarget::History),
                right,
                cx.new(|_| Empty).into(),
            )
        };
        let panel = host
            .open_side_panel(&repo, request(feature.clone(), cx), cx)
            .unwrap();
        let other = host
            .open_side_panel(&repo, request(second.clone(), cx), cx)
            .unwrap();
        assert_eq!(panel.placement(cx), Some(right));
        assert_eq!(other.placement(cx), Some(right));
        assert!(matches!(
            host.open_side_panel(&repo, request(feature.clone(), cx), cx),
            Err(HostError::InvalidRequest(_))
        ));
        panel.move_to(left, cx).unwrap();
        assert_eq!(panel.placement(cx), Some(left));
        assert_eq!(other.placement(cx), Some(right));
        panel.close(cx);
        assert_eq!(
            host.side_panel_layout(&feature, cx).unwrap().placement,
            Some(left)
        );
        assert_eq!(
            host.side_panel_layout(&second, cx).unwrap().placement,
            Some(right)
        );
        let reopened = host
            .open_side_panel(&repo, request(feature.clone(), cx), cx)
            .unwrap();
        assert_eq!(panel.move_to(left, cx), Err(HostError::PanelClosed));
        panel.close(cx);
        assert_eq!(reopened.placement(cx), Some(right));
        fake.close_repository(&repo, cx);
        assert_eq!(other.placement(cx), None);
        assert_eq!(reopened.placement(cx), None);
        assert!(matches!(
            host.open_side_panel(&repo, request(feature, cx), cx),
            Err(HostError::RepositoryClosed)
        ));
    });
}

#[gpui::test]
fn history_rejects_linked_worktree_targets_before_navigation(cx: &mut gpui::TestAppContext) {
    let fake = FakeWindowHost::new(WindowId::from(2));
    let host = fake.host();
    let repo = fake.open_repository("repo");
    let target = DiffTarget::working_tree("src/file".into(), DiffArea::Unstaged)
        .in_worktree("linked".into());
    cx.update(|cx| {
        let before = fake.requests().len();
        assert!(matches!(
            host.open_history_diff(&repo, target, Some(SidePanelPlacement::LeftEdge), cx),
            Err(HostError::InvalidRequest(_))
        ));
        assert_eq!(fake.requests().len(), before);
        assert!(fake.take_dispatched().is_empty());
    });
}

#[gpui::test]
fn extensions_can_open_a_history_diff_with_or_without_a_placement(cx: &mut gpui::TestAppContext) {
    let fake = FakeWindowHost::new(WindowId::from(2));
    let host = fake.host();
    let repo = fake.open_repository("repo");
    let target = DiffTarget::working_tree("src/file".into(), DiffArea::Unstaged);
    cx.update(|cx| {
        for placement in [Some(SidePanelPlacement::LeftEdge), None] {
            host.open_history_diff(&repo, target.clone(), placement, cx).unwrap();
            assert!(matches!(fake.requests().last(), Some(HostRequest::OpenHistoryDiff { repository, placement: shown, target: requested }) if repository == &repo && *shown == placement && requested == &target));
            assert!(matches!(fake.take_dispatched().as_slice(), [Msg::SelectDiff { repo_id, target: selected }] if *repo_id == repo.repo_id() && selected == &target));
        }
        fake.close_repository(&repo, cx);
        assert_eq!(host.open_history_diff(&repo, target, None, cx), Err(HostError::RepositoryClosed));
        assert!(fake.take_dispatched().is_empty());
    });
}

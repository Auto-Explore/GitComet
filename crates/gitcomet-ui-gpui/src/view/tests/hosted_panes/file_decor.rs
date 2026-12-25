//! A hosted pane's file decoration: asked for each file it loads, held
//! while the file stays loaded, let go of with `FileReleased`.

use super::*;
use crate::view::hosted::diff_pane::DiffPaneView;
use gitcomet_extension_api::{DiffFile, DiffFileDecor, DiffPaneEvent};
use gitcomet_ui_kit::test_support::{TestWindows as _, VisualTestContext};
use std::cell::RefCell;
use std::rc::Rc;

fn unstaged(path: &str) -> DiffFile {
    DiffFile::Target(DiffTarget::working_tree(path.into(), DiffArea::Unstaged))
}

/// What a pane's owner saw of its file decoration: the files it was asked
/// for and the files the pane let go of, in order.
#[derive(Clone, Default)]
struct Owner {
    asked: Rc<RefCell<Vec<DiffFile>>>,
    released: Rc<RefCell<Vec<DiffFile>>>,
    /// The pane, once made: the decoration reads it, which panics while the
    /// pane or its renderer is being drawn.
    pane: Rc<RefCell<Option<gpui::Entity<DiffPaneView>>>>,
}

impl Owner {
    fn options(&self) -> DiffPaneOptions {
        let (asked, released, pane) =
            (self.asked.clone(), self.released.clone(), self.pane.clone());
        DiffPaneOptions {
            file_decor: Some(Rc::new(move |file, app| {
                if let Some(pane) = pane.borrow().as_ref()
                    && let Some(renderer) = pane.read(app).renderer()
                {
                    let _ = renderer.read(app).hosted_row_height();
                }
                asked.borrow_mut().push(file.clone());
                DiffFileDecor::default()
            })),
            on_event: Some(Rc::new(move |event, _| {
                if let DiffPaneEvent::FileReleased(file) = event {
                    released.borrow_mut().push(file);
                }
            })),
            ..DiffPaneOptions::default()
        }
    }

    fn asked(&self) -> Vec<DiffFile> {
        self.asked.borrow().clone()
    }

    fn released(&self) -> Vec<DiffFile> {
        self.released.borrow().clone()
    }
}

/// Draws `cx`'s window, then reads `ready`.
fn drawn(cx: &mut VisualTestContext, ready: impl FnOnce(&mut VisualTestContext) -> bool) -> bool {
    cx.update(|window, app| {
        let _ = window.draw(app);
    });
    cx.run_until_parked();
    ready(cx)
}

/// The pane asks for its file once it opens it and again on a refresh,
/// which lets go of nothing; a refresh of a file it does not show asks for
/// nothing. Retargeting lets go of the old file before the new one is
/// asked for, and dropping the pane lets go of the last.
#[gpui::test]
fn a_pane_lets_go_of_a_files_decoration_when_retargeted_or_dropped_but_not_on_refresh(
    cx: &mut gpui::TestAppContext,
) {
    let (_dir, store, view, app_cx) = open_repository(cx);
    let owner = Owner::default();
    let pane = app_cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        let repository = host.active_repository(app).unwrap().unwrap();
        let pane = host
            .create_diff_pane(
                &repository,
                DiffTarget::working_tree("a.rs".into(), DiffArea::Unstaged),
                owner.options(),
                app,
            )
            .unwrap();
        *owner.pane.borrow_mut() = pane.view().downcast::<DiffPaneView>().ok();
        pane
    });
    let mounted = pane.view();
    let (holder, cx) = cx.open_view(move |_, _| PaneHolder(mounted));
    settle(cx, &view, &store, "a.rs", |cx| {
        drawn(cx, |cx| cx.update(|_, app| !pane.is_loading(app)))
    });
    assert_eq!(owner.asked(), vec![unstaged("a.rs")]);

    cx.update(|_, app| pane.refresh_file(&unstaged("a.rs"), app));
    cx.update(|_, app| pane.refresh_file(&unstaged("b.rs"), app));
    cx.run_until_parked();
    assert_eq!(owner.asked(), vec![unstaged("a.rs"), unstaged("a.rs")]);
    assert_eq!(owner.released(), Vec::new(), "a refresh lets go of nothing");

    cx.update(|_, app| {
        pane.set_target(
            DiffTarget::working_tree("b.rs".into(), DiffArea::Unstaged),
            app,
        )
    });
    settle(cx, &view, &store, "b.rs", |cx| {
        drawn(cx, |cx| cx.update(|_, app| !pane.is_loading(app)))
    });
    assert_eq!(owner.released(), vec![unstaged("a.rs")]);
    assert_eq!(
        owner.asked(),
        vec![unstaged("a.rs"), unstaged("a.rs"), unstaged("b.rs")]
    );

    *owner.pane.borrow_mut() = None;
    drop(pane);
    cx.update(|_, app| {
        let empty: gpui::AnyView = app.new(|_| gpui::Empty).into();
        holder.update(app, |holder, cx| {
            holder.0 = empty;
            cx.notify();
        })
    });
    settle(
        cx,
        &view,
        &store,
        "the dropped pane to let go of b.rs",
        |cx| drawn(cx, |_| owner.released().len() == 2),
    );
    assert_eq!(owner.released(), vec![unstaged("a.rs"), unstaged("b.rs")]);
}

/// A snapshot pane decorates its one file: a new snapshot lets go of the
/// old one's decoration and asks again.
#[gpui::test]
fn a_new_snapshot_lets_go_of_the_old_ones_decoration_and_asks_again(cx: &mut gpui::TestAppContext) {
    let (_dir, _store, view, cx) = open_repository(cx);
    let owner = Owner::default();
    let pane = cx.update(|_, app| {
        let host = view.read(app).extension_window.as_ref().unwrap().host();
        host.create_snapshot_pane(
            DiffSnapshot::new("notes.txt", "one\n", "two\n"),
            owner.options(),
            app,
        )
        .unwrap()
    });
    cx.run_until_parked();
    assert_eq!(owner.asked(), vec![DiffFile::Snapshot]);

    cx.update(|_, app| pane.set_snapshot(DiffSnapshot::new("other.txt", "a\n", "b\n"), app));
    cx.run_until_parked();
    assert_eq!(owner.released(), vec![DiffFile::Snapshot]);
    assert_eq!(owner.asked(), vec![DiffFile::Snapshot, DiffFile::Snapshot]);
}

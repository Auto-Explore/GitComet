use crate::components::ToastKind;
use gpui::{App, Context, Entity, WindowId, context::AppContextEntity};

struct Notifications(Entity<Clipboard>);
crate::global_state!(Notifications);

struct Clipboard;
impl gpui::EventEmitter<Notice> for Clipboard {}

struct Notice {
    window: WindowId,
    kind: ToastKind,
    message: String,
}

pub fn on_clipboard_notification<T: 'static>(
    window: WindowId,
    cx: &mut Context<T>,
    show: impl Fn(&mut T, ToastKind, String, &mut Context<T>) + 'static,
) {
    let clipboard = if let Some(notifications) = cx.try_read_global::<Notifications>() {
        notifications.0.clone()
    } else {
        let clipboard = cx.new(|_| Clipboard);
        crate::globals::set(cx, Notifications(clipboard.clone()));
        clipboard
    };
    cx.subscribe(&clipboard, move |this, _, notice, cx| {
        if notice.window == window {
            show(this, notice.kind, notice.message.clone(), cx);
        }
    })
    .detach();
}

pub(super) fn report(window: WindowId, copied: bool, success: String, cx: &mut App) {
    let Some(notifications) = cx.try_read_global::<Notifications>() else {
        return;
    };
    let clipboard = notifications.0.clone();
    let (kind, message) = if copied {
        (ToastKind::Success, success)
    } else {
        (
            ToastKind::Error,
            "Could not write to the clipboard.".to_owned(),
        )
    };
    cx.emit(
        &clipboard,
        Notice {
            window,
            kind,
            message,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::{ToastKind, on_clipboard_notification};
    use crate::clipboard::{
        CopySource, FILE_CLIPBOARD, copy_selected_text, copy_text, files_revision, read_text,
        write_files, write_text, write_text_with,
    };
    use gpui::{Context, Render, TestAppContext, Window};

    #[derive(Default)]
    struct Receiver(Vec<(ToastKind, String)>);

    impl Receiver {
        fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
            on_clipboard_notification(
                window.window_handle().window_id(),
                cx,
                |this, kind, message, _| {
                    this.0.push((kind, message));
                },
            );
            Self::default()
        }
    }

    impl Render for Receiver {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui::IntoElement {
            gpui::div()
        }
    }

    #[gpui::test]
    fn only_the_initiating_window_confirms_each_user_copy(cx: &mut TestAppContext) {
        let mut other = cx.clone();
        let (first, left) = cx.add_window_view(Receiver::new);
        let (second, right) = other.add_window_view(Receiver::new);
        left.update(|window, app| {
            let id = window.window_handle().window_id();
            for subject in ["Branch name", "Absolute path"] {
                copy_text(id, "private".into(), CopySource::ContextMenu, subject, app);
            }
            copy_text(id, String::new(), CopySource::ContextMenu, "Empty", app);
            first.update(app, |_, cx| {
                assert_eq!(read_text(cx).as_deref(), Some("private"))
            });
            write_text(app, String::new(), CopySource::ContextMenu);
        });
        left.update(|_, app| {
            assert_eq!(
                first.read(app).0,
                [
                    (
                        ToastKind::Success,
                        "Branch name copied to clipboard".to_owned()
                    ),
                    (
                        ToastKind::Success,
                        "Absolute path copied to clipboard".to_owned()
                    ),
                ]
            )
        });
        right.update(|_, app| assert!(second.read(app).0.is_empty()));
    }

    #[gpui::test]
    fn a_delayed_wayland_copy_requires_focus_at_completion(cx: &mut TestAppContext) {
        use crate::clipboard::{ClipboardSnapshot, snapshot};

        let (receiver, cx) = cx.add_window_view(Receiver::new);
        let pending = cx.update(|window, app| {
            window.activate();
            ClipboardSnapshot {
                requires_focus: true,
                ..snapshot(app)
            }
        });
        let revision = files_revision();
        cx.deactivate_window();
        cx.update(|window, app| {
            pending.copy_text_if_unchanged(
                window.window_handle().window_id(),
                "changes".into(),
                CopySource::ContextMenu,
                "Commit changes",
                app,
            );
        });
        assert_eq!(files_revision(), revision);
        cx.update(|_, app| {
            receiver.update(app, |_, cx| assert!(read_text(cx).is_none()));
            assert_eq!(
                receiver.read(app).0,
                [(
                    ToastKind::Error,
                    "Could not write to the clipboard.".to_owned()
                )]
            );
        });
    }

    #[gpui::test]
    fn copying_a_selected_blank_line_is_distinct_from_no_selection(cx: &mut TestAppContext) {
        let (receiver, cx) = cx.add_window_view(Receiver::new);
        cx.update(|window, app| {
            let id = window.window_handle().window_id();
            let source = CopySource::DiffContextMenu;
            write_text(app, "previous".into(), source);
            copy_selected_text(id, None, source, app);
            receiver.update(app, |_, cx| {
                assert_eq!(read_text(cx).as_deref(), Some("previous"))
            });
            copy_selected_text(id, Some(String::new()), source, app);
        });
        cx.update(|_, app| {
            receiver.update(app, |receiver, cx| {
                assert!(read_text(cx).is_none());
                assert_eq!(
                    receiver.0,
                    [(
                        ToastKind::Success,
                        "Selected text copied to clipboard".to_owned()
                    )]
                );
            });
        });
    }

    #[gpui::test]
    fn file_transfers_confirm_the_user_action_once_and_preserve_ownership(cx: &mut TestAppContext) {
        use crate::clipboard::{complete_file_move, copy_files, read_files};
        use gpui::FileTransferOperation::{Copy, Move};

        let (receiver, cx) = cx.add_window_view(Receiver::new);
        cx.update(|window, app| {
            let id = window.window_handle().window_id();
            receiver.update(app, |_, cx| {
                let revision = files_revision();
                assert!(!copy_files(id, Vec::new(), Copy, None, cx));
                assert_eq!(files_revision(), revision);
                let paths = vec!["a".into(), "b".into()];
                assert!(copy_files(id, paths.clone(), Move, Some(41), cx));
                assert_eq!(read_files(cx).unwrap().ownership, 41);
                complete_file_move(cx, 41, &paths[..1]);
                let remaining = read_files(cx).unwrap();
                assert_eq!(remaining.ownership, 41);
                assert_eq!(remaining.paths, paths[1..]);
                complete_file_move(cx, 41, &paths[1..]);
                assert!(read_files(cx).is_none());
            });
        });
        cx.update(|_, app| {
            assert_eq!(
                receiver.read(app).0,
                [(ToastKind::Success, "2 items cut to clipboard".to_owned())]
            );
        });
    }

    #[gpui::test]
    fn a_rejected_copy_reports_the_error_and_keeps_the_file_clipboard(cx: &mut TestAppContext) {
        let (view, cx) = cx.add_window_view(Receiver::new);
        cx.update(|window, app| {
            view.update(app, |_, cx| {
                write_files(
                    cx,
                    vec!["notes.txt".into()],
                    gpui::FileTransferOperation::Move,
                );
            });
            let revision = files_revision();
            let success = (window.window_handle().window_id(), "Copied".to_owned());
            assert!(!write_text_with(app, Some(success), |_| false));
            assert_eq!(files_revision(), revision);
            assert!(FILE_CLIPBOARD.with_borrow(Option::is_some));
            write_text(app, String::new(), CopySource::ContextMenu);
            assert!(FILE_CLIPBOARD.with_borrow(Option::is_none));
        });
        cx.update(|_, app| {
            assert_eq!(
                view.read(app).0,
                [(
                    ToastKind::Error,
                    "Could not write to the clipboard.".to_owned()
                ),]
            )
        });
    }
}

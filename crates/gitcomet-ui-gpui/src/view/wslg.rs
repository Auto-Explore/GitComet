//! WSLg presents each Linux surface as a separate Windows RemoteApp window.
//! Neither Wayland nor Xwayland exposes its desktop position, and WSLg can
//! ignore activation requests. Use one optional interop process for both.

use super::{GitCometView, GitCometViewMode, pop_out::PopOutView};
use gitcomet_state::session::{PortableWindowPlacement, SavedWindowState, WslgWindowPosition};
use gpui::{AnyWindowHandle, App, AsyncApp, Context, WindowId};
use smol::channel::{Receiver, Sender, unbounded};
use smol::process::Child;
use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::time::Instant;

mod host;

struct Bridge {
    requests: Sender<Request>,
    input_serial: Cell<u64>,
    // Drop the WSL interop process on quit even if the GPUI event loop
    // stops before the task can observe its closed channel.
    child: Option<Child>,
}

impl gpui::Global for Bridge {}

type OnMove = Box<dyn Fn(WslgWindowPosition, &mut App)>;

struct Watch {
    handle: AnyWindowHandle,
    tag: String,
    restore: Option<WslgWindowPosition>,
    bound_at: Option<Instant>,
    on_move: OnMove,
}

type Watches = HashMap<WindowId, Watch>;

enum Request {
    Watch(Watch),
    Forget(WindowId),
    Focus(Focus),
}

#[derive(Clone, Copy)]
struct Focus {
    source: AnyWindowHandle,
    target: AnyWindowHandle,
    serial: u64,
}

impl Focus {
    fn current(self, cx: &App) -> bool {
        if input_serial(cx) != Some(self.serial) {
            return false;
        }
        // On remap WSLg can already give the Linux keyboard to the target
        // while Windows still has the source in front. The host checks the
        // real foreground HWND before activation. Both ends must stay open.
        match cx.active_window() {
            Some(active) if active == self.source => cx.windows().contains(&self.target),
            Some(active) if active == self.target => cx.windows().contains(&self.source),
            _ => false,
        }
    }
}

/// Overlap interop startup with renderer initialization. The first HWND
/// cannot be identified until WSLg maps the main window.
pub(crate) fn prepare(mode: GitCometViewMode) -> Option<impl FnOnce(&mut App)> {
    if mode != GitCometViewMode::Normal
        || !crate::ui_runtime::current().launches_applications()
        || std::env::var_os("WSL_INTEROP").is_none_or(|path| path.is_empty())
        || std::env::var("WSL2_GUI_APPS_ENABLED").as_deref() != Ok("1")
    {
        return None;
    }
    let sockets = host::display_sockets()?;
    let starting =
        smol::unblock(move || host::same_socket(&sockets.0, sockets.1).then(host::spawn));
    Some(move |cx: &mut App| {
        let receiver = install(cx);
        cx.spawn(async move |cx| {
            if let Some(first) = starting.await {
                host::run(receiver, first, cx).await;
            } else {
                // A nested compositor or X server can inherit WSLg's environment.
                cx.update(|cx| cx.remove_global::<Bridge>());
            }
        })
        .detach();
    })
}

fn install(cx: &mut App) -> Receiver<Request> {
    let (requests, receiver) = unbounded();
    cx.set_global(Bridge {
        requests,
        input_serial: Cell::new(0),
        child: None,
    });
    cx.intercept_keystrokes(|_, _, cx| cancel_focus(cx))
        .detach();
    cx.on_window_closed(|cx, id| send(Request::Forget(id), cx))
        .detach();
    cx.on_app_quit(|cx| {
        if cx.has_global::<Bridge>() {
            let bridge = cx.global_mut::<Bridge>();
            bridge.requests.close();
            bridge.child = None;
        }
        async {}
    })
    .detach();
    receiver
}

pub(super) fn watch<V: 'static>(
    handle: AnyWindowHandle,
    previous: Option<&PortableWindowPlacement>,
    cx: &mut Context<V>,
    on_move: impl Fn(&mut V, WslgWindowPosition, &mut Context<V>) + 'static,
) {
    if !cx.has_global::<Bridge>() {
        return;
    }
    let owner = cx.weak_entity();
    send(
        Request::Watch(Watch {
            handle,
            tag: format!("{:016x}", RandomState::new().hash_one(handle.window_id())),
            restore: previous.and_then(|p| p.wslg_position),
            bound_at: None,
            on_move: Box::new(move |position, cx| {
                let _ = owner.update(cx, |view, cx| on_move(view, position, cx));
            }),
        }),
        cx,
    );
}

pub(super) fn moved(
    placement: Option<&PortableWindowPlacement>,
    position: WslgWindowPosition,
) -> Option<PortableWindowPlacement> {
    let placement = placement?;
    if placement.state != SavedWindowState::Windowed || placement.wslg_position == Some(position) {
        return None;
    }
    Some(PortableWindowPlacement {
        wslg_position: Some(position),
        ..placement.clone()
    })
}

pub(super) fn input_serial(cx: &App) -> Option<u64> {
    cx.try_global::<Bridge>()
        .map(|bridge| bridge.input_serial.get())
}

pub(crate) fn active(cx: &App) -> bool {
    cx.has_global::<Bridge>()
}

/// Starting the interop process may take longer than the interval between
/// keystrokes. Do not steal focus after another interaction in either window.
pub(super) fn cancel_focus(cx: &App) {
    if let Some(bridge) = cx.try_global::<Bridge>() {
        // This runs for every keystroke. No view observes the serial.
        bridge
            .input_serial
            .set(bridge.input_serial.get().wrapping_add(1));
    }
}

pub(super) fn focus(source: AnyWindowHandle, target: AnyWindowHandle, cx: &mut App) {
    cancel_focus(cx);
    if let Some(serial) = input_serial(cx) {
        send(
            Request::Focus(Focus {
                source,
                target,
                serial,
            }),
            cx,
        );
    }
}

fn send(request: Request, cx: &App) {
    if let Some(bridge) = cx.try_global::<Bridge>() {
        let _ = bridge.requests.try_send(request);
    }
}

#[cfg(test)]
pub(super) struct MockHost(Receiver<Request>);

#[cfg(test)]
impl MockHost {
    pub(super) fn install(cx: &mut App) -> Self {
        Self(install(cx))
    }

    pub(super) fn next_focus(&self) -> Option<(AnyWindowHandle, u64)> {
        while let Ok(request) = self.0.try_recv() {
            if let Request::Focus(focus) = request {
                return Some((focus.target, focus.serial));
            }
        }
        None
    }

    pub(super) fn next_window(
        &self,
        handle: AnyWindowHandle,
    ) -> (Option<WslgWindowPosition>, OnMove) {
        loop {
            if let Request::Watch(watch) = self.0.try_recv().expect("window registration") {
                assert_eq!(watch.handle, handle);
                return (watch.restore, watch.on_move);
            }
        }
    }
}

fn set_prefix(handle: AnyWindowHandle, prefix: &str, cx: &mut AsyncApp) -> Option<()> {
    handle
        .update(cx, |root, window, cx| {
            // GPUI's Linux window_title() is empty. Read the current title on
            // both calls in case the workspace changed during discovery.
            let title = if let Ok(view) = root.clone().downcast::<PopOutView>() {
                view.read(cx).title.to_string()
            } else {
                root.downcast::<GitCometView>()
                    .ok()?
                    .read(cx)
                    .native_window_title
                    .clone()
            };
            window.set_window_title(&format!("{prefix}{title}"));
            // WSLg forwards the new title when the surface commits a frame.
            window.refresh();
            Some(())
        })
        .ok()?
}

#[cfg(test)]
#[gpui::test]
fn remap_can_reach_the_target_before_windows_activates_it(cx: &mut gpui::TestAppContext) {
    let source = cx.add_window(|_, _| gpui::Empty);
    let target = cx.add_window(|_, _| gpui::Empty);
    let other = cx.add_window(|_, _| gpui::Empty);
    let _host = cx.update(MockHost::install);
    let request = Focus {
        source: source.into(),
        target: target.into(),
        serial: cx.update(|app| input_serial(app).unwrap()),
    };
    for (window, current) in [
        (source, true),
        (target, true),
        (other, false),
        (target, true),
    ] {
        window.update(cx, |_, window, _| window.activate()).unwrap();
        assert_eq!(cx.update(|app| request.current(app)), current);
    }
    cx.update(|app| cancel_focus(app));
    assert!(!cx.update(|app| request.current(app)));
    let fresh = Focus {
        serial: cx.update(|app| input_serial(app).unwrap()),
        ..request
    };
    source
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    assert!(!cx.update(|app| fresh.current(app)));
}

#[cfg(test)]
#[test]
fn host_moves_only_update_the_normal_position() {
    let position = WslgWindowPosition { x: -850, y: 30 };
    let origin = WslgWindowPosition { x: 0, y: 0 };
    let mut placement = PortableWindowPlacement {
        wslg_position: Some(position),
        ..Default::default()
    };
    assert!(moved(Some(&placement), position).is_none());
    assert_eq!(
        moved(Some(&placement), origin).unwrap().wslg_position,
        Some(origin)
    );
    for state in [SavedWindowState::Maximized, SavedWindowState::Fullscreen] {
        placement.state = state;
        assert!(moved(Some(&placement), origin).is_none());
    }
}

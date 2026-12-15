//! WSLg exposes Linux windows as Windows RemoteApp surfaces. Its X window
//! manager rejects focus changes outside the compositor. Use Windows interop
//! only for explicit keyboard transfers and returning an unsolicited preview.

use super::{GitCometView, GitCometViewMode, pop_out::PopOutView};
use gpui::{AnyWindowHandle, App, AsyncApp, WindowId};
use smol::channel::{Receiver, Sender, unbounded};
use smol::process::Child;
use std::cell::Cell;

mod host;

struct Bridge {
    requests: Sender<Request>,
    input_serial: Cell<u64>,
    // Drop the WSL interop process on quit even if the GPUI event loop
    // stops before the task can observe its closed channel.
    child: Option<Child>,
}

impl gpui::Global for Bridge {}

enum Request {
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

pub(crate) fn initialize(mode: GitCometViewMode, cx: &mut App) {
    use crate::linux_gui_env::LinuxDisplay;
    if mode != GitCometViewMode::Normal
        || !crate::ui_runtime::current().launches_applications()
        || std::env::var_os("WSL_INTEROP").is_none_or(|path| path.is_empty())
        || host::PROGRAM.is_empty()
        || !matches!(
            LinuxDisplay::current(),
            Some(LinuxDisplay::WslgX11 | LinuxDisplay::WslgWayland)
        )
    {
        return;
    }
    let requests = install(cx);
    cx.spawn(async move |cx| host::run(requests, cx).await)
        .detach();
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

pub(super) fn input_serial(cx: &App) -> Option<u64> {
    cx.try_global::<Bridge>()
        .map(|bridge| bridge.input_serial.get())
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

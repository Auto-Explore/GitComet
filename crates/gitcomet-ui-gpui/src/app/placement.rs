//! Window placement: saved frames, displays, and cascading restored windows.

use super::*;
#[cfg(target_os = "linux")]
use crate::linux_gui_env::LinuxDisplay;

type WaitingWork = Box<dyn FnOnce(&mut App)>;

/// Windows asked for that do not exist yet. GPUI creates a window after the
/// update that asks for it, so until then nothing can find it.
#[derive(Default)]
struct OpeningWindows {
    count: usize,
    /// What waits for them, in the order it was asked for.
    waiting: Vec<WaitingWork>,
}
gitcomet_ui_kit::global_state!(OpeningWindows);

pub(crate) fn windows_are_opening(cx: &App) -> bool {
    cx.try_global::<OpeningWindows>()
        .is_some_and(|opening| opening.count > 0)
}

/// Runs `work` as soon as no window is being opened: at once, or after the
/// windows on their way exist. What reuses an open window or opens one goes
/// through here, so that two requests in a row do not open two.
pub(crate) fn when_windows_are_open(cx: &mut App, work: impl FnOnce(&mut App) + 'static) {
    if windows_are_opening(cx) {
        gitcomet_ui_kit::globals::update_default::<OpeningWindows, _>(cx, |opening| {
            opening.waiting.push(Box::new(work));
        });
    } else {
        work(cx);
    }
}

/// Opens a window and then hands it to `opened`.
///
/// WSLg needs the normal X11 window mapped before a maximize or fullscreen
/// request. GPUI normally sends that request during creation, when WSLg
/// still has a temporary origin of (0, 0) for the restore rectangle.
pub(crate) fn open_placed_window<V: gpui::Render + 'static>(
    cx: &mut App,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> gpui::Entity<V> + 'static,
    opened: impl FnOnce(anyhow::Result<gpui::WindowHandle<V>>, &mut App) + 'static,
) {
    #[cfg(target_os = "linux")]
    let (options, restored) = match options.window_bounds {
        Some(state @ (WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds)))
            if LinuxDisplay::current() == Some(LinuxDisplay::WslgX11) =>
        {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..options
            };
            (options, Some(state))
        }
        _ => (options, None),
    };
    let opening = cx.open_window(options, move |window, cx| {
        #[cfg(target_os = "linux")]
        if let Some(state) = restored {
            restore_after_x11_map(window, state, 10);
        }
        gitcomet_ui_kit::current_window::enter(window, cx);
        build(window, cx)
    });
    gitcomet_ui_kit::globals::update_default::<OpeningWindows, _>(cx, |opening| {
        opening.count += 1;
    });
    cx.spawn(async move |cx| {
        let window = opening.await;
        cx.update(|cx| {
            opened(window, cx);
            let waiting =
                gitcomet_ui_kit::globals::update_default::<OpeningWindows, _>(cx, |opening| {
                    opening.count -= 1;
                    match opening.count {
                        0 => std::mem::take(&mut opening.waiting),
                        _ => Vec::new(),
                    }
                });
            // One of these may open a window that the ones after it wait for.
            for work in waiting {
                when_windows_are_open(cx, work);
            }
        });
    })
    .detach();
}

#[cfg(target_os = "linux")]
fn restore_after_x11_map(window: &Window, state: WindowBounds, frames_left: u8) {
    window.on_next_frame(move |window, _| {
        if window.is_maximized() || window.is_fullscreen() {
            return;
        }
        // A pop-out can paint before its first real ConfigureNotify. Wait
        // for its normal frame, with a bound in case WSLg constrained it.
        if frames_left > 0
            && xwayland_frame(window.bounds(), window.scale_factor())
                != frame_from_bounds(state.get_bounds())
        {
            restore_after_x11_map(window, state, frames_left - 1);
        } else if matches!(state, WindowBounds::Fullscreen(_)) {
            window.toggle_fullscreen();
        } else {
            window.zoom_window();
        }
    });
}

#[cfg(target_os = "linux")]
/// WSLg sends a 0x0 Wayland configure on fullscreen exit, leaving the size
/// up to the client. GPUI handles this for unmaximize, but on fullscreen
/// exit it can leave the surface at desktop size without a bounds event.
pub(super) fn prepare_wslg_fullscreen_exit(window: &Window, cx: &mut App) {
    use std::time::Duration;
    if LinuxDisplay::current() != Some(LinuxDisplay::WslgWayland) {
        return;
    }
    let WindowBounds::Fullscreen(normal) = window.window_bounds() else {
        return;
    };
    let handle = window.window_handle();
    let fullscreen_size = window.bounds().size;
    cx.spawn(async move |cx| {
        for _ in 0..20 {
            smol::Timer::after(Duration::from_millis(16)).await;
            let pending = handle.update(cx, |_, window, _| {
                if window.is_fullscreen() {
                    return true;
                }
                if !window.is_maximized() && window.bounds().size == fullscreen_size {
                    window.resize(normal.size);
                }
                false
            });
            if !matches!(pending, Ok(true)) {
                break;
            }
        }
    })
    .detach();
}

// XWayland maps the requested origin to the outside of its native frame,
// while GPUI later reports the client origin. Account for the 6 px border,
// 27 px title bar and GPUI's 2 device pixel adjustment in X11 CreateWindow.
// Handle this in device space before rounding back to logical pixels.
#[cfg(target_os = "linux")]
fn xwayland_frame(mut bounds: Bounds<Pixels>, scale: f32) -> session::SavedWindowFrame {
    bounds.origin.x -= px((6.0 + 2.0) / scale);
    bounds.origin.y -= px(27.0 / scale);
    frame_from_bounds(bounds)
}

#[cfg(target_os = "linux")]
fn migrate_wslg_frame(
    frame: session::SavedWindowFrame,
    position: Option<session::WslgWindowPosition>,
) -> session::SavedWindowFrame {
    // Older sessions recorded the Windows proxy's outer corner, including
    // XWayland's 32 px shadow. Consume it once, before the normal display
    // rebase and offscreen clamp. No host window is moved after mapping.
    match position {
        Some(origin) => session::SavedWindowFrame {
            x: origin.x.saturating_add(32 - 2),
            y: origin.y.saturating_add(32),
            ..frame
        },
        None => frame,
    }
}

pub(super) fn frame_from_bounds(bounds: Bounds<Pixels>) -> session::SavedWindowFrame {
    let x: f32 = bounds.origin.x.into();
    let y: f32 = bounds.origin.y.into();
    let width: f32 = bounds.size.width.into();
    let height: f32 = bounds.size.height.into();
    session::SavedWindowFrame {
        x: x.round() as i32,
        y: y.round() as i32,
        width: width.round().max(1.0) as u32,
        height: height.round().max(1.0) as u32,
    }
}

pub(super) fn bounds_from_frame(frame: session::SavedWindowFrame) -> Bounds<Pixels> {
    Bounds::new(
        point(px(frame.x as f32), px(frame.y as f32)),
        size(px(frame.width as f32), px(frame.height as f32)),
    )
}

pub(super) fn captured_normal_frame(
    state: session::SavedWindowState,
    reported_frame: session::SavedWindowFrame,
    previous: Option<&session::PortableWindowPlacement>,
) -> session::SavedWindowFrame {
    match state {
        session::SavedWindowState::Windowed => reported_frame,
        session::SavedWindowState::Maximized | session::SavedWindowState::Fullscreen => previous
            .and_then(|placement| placement.normal_frame)
            .unwrap_or(reported_frame),
    }
}

pub(super) fn display_uuid(display: &dyn gpui::PlatformDisplay) -> Option<String> {
    display.uuid().ok().map(|uuid| uuid.to_string())
}

pub(crate) fn restored_window_bounds(
    placement: &session::PortableWindowPlacement,
    fallback_size: Size<Pixels>,
    min_size: Size<Pixels>,
    window: crate::workspaces::WorkspaceWindow,
    cx: &mut App,
) -> (WindowBounds, Option<DisplayId>) {
    let displays = cx.displays();
    let display = placement
        .display_id
        .as_deref()
        .and_then(|wanted| {
            displays
                .iter()
                .find(|display| display_uuid(display.as_ref()).as_deref() == Some(wanted))
                .cloned()
        })
        .or_else(|| cx.primary_display())
        .or_else(|| displays.first().cloned());
    let display_id = display.as_ref().map(|display| display.id());

    let Some(saved_frame) = placement.normal_frame else {
        return (
            WindowBounds::Windowed(Bounds::centered(display_id, fallback_size, cx)),
            display_id,
        );
    };
    #[cfg(target_os = "linux")]
    let saved_frame = if LinuxDisplay::current() == Some(LinuxDisplay::WslgX11) {
        migrate_wslg_frame(saved_frame, placement.wslg_position)
    } else {
        saved_frame
    };
    let current_visible = display
        .as_ref()
        .map(|display| frame_from_bounds(display.visible_bounds()))
        .unwrap_or(saved_frame);
    let minimum_width: f32 = min_size.width.into();
    let minimum_height: f32 = min_size.height.into();
    let frame = crate::workspaces::rebase_window_frame(
        saved_frame,
        placement.captured_visible_frame,
        current_visible,
        minimum_width.round().max(1.0) as u32,
        minimum_height.round().max(1.0) as u32,
    );
    let frame = match window {
        crate::workspaces::WorkspaceWindow::ExternalDiff => frame,
        crate::workspaces::WorkspaceWindow::Main => {
            let occupied_frames = cx
                .windows()
                .into_iter()
                .filter_map(|handle| {
                    handle
                        .update(cx, |_root, window, cx| {
                            let window_display = window.display(cx).map(|display| display.id());
                            (
                                window_display,
                                frame_from_bounds(window.window_bounds().get_bounds()),
                            )
                        })
                        .ok()
                })
                .filter_map(|(window_display, frame)| {
                    (window_display == display_id).then_some(frame)
                })
                .collect::<Vec<_>>();
            cascade_colliding_window_frame(frame, current_visible, &occupied_frames)
        }
    };
    let bounds = bounds_from_frame(frame);
    let bounds = match (placement.state, window) {
        (session::SavedWindowState::Windowed, _) => WindowBounds::Windowed(bounds),
        (session::SavedWindowState::Maximized, _) => WindowBounds::Maximized(bounds),
        (session::SavedWindowState::Fullscreen, crate::workspaces::WorkspaceWindow::Main) => {
            WindowBounds::Fullscreen(bounds)
        }
        // A diff window that closed full screen comes back at its normal
        // frame, rather than taking a Space of its own for every diff.
        (
            session::SavedWindowState::Fullscreen,
            crate::workspaces::WorkspaceWindow::ExternalDiff,
        ) => WindowBounds::Windowed(bounds),
    };
    (bounds, display_id)
}

/// Bounds for a new window of `size` with no saved frame of its own: centred
/// over `opener` and kept on `opener`'s display, not the primary one.
pub(crate) fn bounds_centered_over(
    opener: &Window,
    size: Size<Pixels>,
    min_size: Size<Pixels>,
    cx: &mut App,
) -> (WindowBounds, Option<DisplayId>) {
    let centered = Bounds::centered_at(opener.bounds().center(), size);
    let placement = session::PortableWindowPlacement {
        normal_frame: Some(frame_from_bounds(centered)),
        state: session::SavedWindowState::Windowed,
        tiled: None,
        ..capture_window_placement(opener, &*cx, None)
    };
    restored_window_bounds(
        &placement,
        size,
        min_size,
        crate::workspaces::WorkspaceWindow::ExternalDiff,
        cx,
    )
}

pub(super) fn cascade_colliding_window_frame(
    frame: session::SavedWindowFrame,
    visible: session::SavedWindowFrame,
    occupied: &[session::SavedWindowFrame],
) -> session::SavedWindowFrame {
    let collides = |candidate: session::SavedWindowFrame| {
        occupied
            .iter()
            .any(|other| other.x == candidate.x && other.y == candidate.y)
    };
    if !collides(frame) {
        return frame;
    }

    let min_x = visible.x;
    let min_y = visible.y;
    let max_x = visible
        .x
        .saturating_add(visible.width.saturating_sub(frame.width) as i32);
    let max_y = visible
        .y
        .saturating_add(visible.height.saturating_sub(frame.height) as i32);
    const CASCADE_OFFSET: i32 = 28;

    for step in 1_i32..=64 {
        let delta = CASCADE_OFFSET.saturating_mul(step);
        let offsets = [
            (delta, delta),
            (-delta, delta),
            (delta, -delta),
            (-delta, -delta),
            (delta, 0),
            (0, delta),
            (-delta, 0),
            (0, -delta),
        ];
        for (dx, dy) in offsets {
            let candidate = session::SavedWindowFrame {
                x: frame.x.saturating_add(dx).clamp(min_x, max_x),
                y: frame.y.saturating_add(dy).clamp(min_y, max_y),
                ..frame
            };
            if candidate != frame && !collides(candidate) {
                return candidate;
            }
        }
    }

    // A display with no travel (for example a window as large as its usable
    // area) cannot be cascaded without violating the on-screen clamp.
    frame
}

pub(crate) fn capture_window_placement<C>(
    window: &Window,
    cx: &C,
    previous: Option<&session::PortableWindowPlacement>,
) -> session::PortableWindowPlacement
where
    C: std::borrow::Borrow<App>,
{
    let app = cx.borrow();
    let display = window.display(app);
    let state = if window.is_fullscreen() {
        session::SavedWindowState::Fullscreen
    } else if window.is_maximized() {
        session::SavedWindowState::Maximized
    } else {
        session::SavedWindowState::Windowed
    };
    let bounds = window.window_bounds().get_bounds();
    let wslg_position = previous.and_then(|placement| placement.wslg_position);
    #[cfg(target_os = "linux")]
    let (reported_frame, wslg_position) = if state == session::SavedWindowState::Windowed
        && LinuxDisplay::current() == Some(LinuxDisplay::WslgX11)
    {
        (xwayland_frame(bounds, window.scale_factor()), None)
    } else {
        (frame_from_bounds(bounds), wslg_position)
    };
    #[cfg(not(target_os = "linux"))]
    let reported_frame = frame_from_bounds(bounds);
    let normal_frame = captured_normal_frame(state, reported_frame, previous);
    let tiled = match window.window_decorations() {
        gpui::Decorations::Client { tiling }
            if tiling.top || tiling.left || tiling.right || tiling.bottom =>
        {
            Some(session::SavedWindowTiling {
                top: tiling.top,
                left: tiling.left,
                right: tiling.right,
                bottom: tiling.bottom,
            })
        }
        _ => None,
    };
    session::PortableWindowPlacement {
        normal_frame: Some(normal_frame),
        wslg_position,
        captured_visible_frame: display
            .as_ref()
            .map(|display| frame_from_bounds(display.visible_bounds())),
        display_id: display
            .as_ref()
            .and_then(|display| display_uuid(display.as_ref())),
        state,
        tiled,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn wslg_x11_reopening_each_window_preserves_its_origin_and_size() {
        for (x, y, width, height) in [
            (0, 0, 980, 680),
            (1467, 393, 1031, 769),
            (-950, 30, 850, 600),
        ] {
            let frame = session::SavedWindowFrame {
                x,
                y,
                width,
                height,
            };
            for scale in [1.0, 1.5, 2.0] {
                let mut client = bounds_from_frame(frame);
                // X11 ConfigureNotify reports the content inside the frame.
                client.origin.x += px(8.0 / scale);
                client.origin.y += px(27.0 / scale);
                assert_eq!(xwayland_frame(client, scale), frame);
            }
        }
    }

    #[test]
    fn wslg_legacy_proxy_position_is_imported_only_once() {
        let frame = session::SavedWindowFrame {
            x: 0,
            y: 0,
            width: 980,
            height: 680,
        };
        let proxy = session::WslgWindowPosition { x: 310, y: 278 };
        let migrated = migrate_wslg_frame(frame, Some(proxy));
        assert_eq!(
            migrated,
            session::SavedWindowFrame {
                x: 340,
                y: 310,
                ..frame
            }
        );
        assert_eq!(migrate_wslg_frame(migrated, None), migrated);
        let client = Bounds::new(point(px(348.0), px(337.0)), bounds_from_frame(frame).size);
        assert_eq!(xwayland_frame(client, 1.0), migrated);
    }
}

//! The foreground bridge is started on demand. A pair of windows shares one
//! pipe. It has no event hooks, position tracking, timers or shell interpreter.

use super::{Bridge, Focus, Request, set_prefix};
use gpui::{AnyWindowHandle, AsyncApp, WindowId};
use smol::channel::Receiver;
use smol::io::{AsyncReadExt as _, AsyncWriteExt as _};
use smol::process::{Child, ChildStdin, ChildStdout, Command};
use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt as _;
use std::process::Stdio;
use std::time::{Duration, Instant};

pub(super) static PROGRAM: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/wslg-focus.exe"));

struct Host {
    input: ChildStdin,
    output: ChildStdout,
}

#[derive(Clone, Copy)]
struct Binding {
    hwnd: u64,
    bound_at: Instant,
    is_diff: bool,
}

type Windows = HashMap<WindowId, Binding>;

// Map a window once without flashing a random identifier in its native
// title bar. The helper decodes one zero-width character per bit, least
// significant first. We restore the current title as soon as it replies.
fn title_prefix(tag: u64) -> String {
    (0..64)
        .map(|bit| {
            if tag & (1 << bit) == 0 {
                '\u{200b}'
            } else {
                '\u{200c}'
            }
        })
        .collect()
}

fn spawn() -> io::Result<(Child, tempfile::TempPath)> {
    // WSL interop needs an executable path. Use only our build's image,
    // opened exclusively with owner-only permissions, never a PATH lookup.
    let name = gitcomet_core::identity::current().executable_name();
    let mut file = tempfile::Builder::new()
        .prefix(&format!("{name}-wslg-"))
        .suffix(".exe")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempfile()?;
    file.write_all(PROGRAM)?;
    let path = file.into_temp_path();
    let child = Command::new(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    Ok((child, path))
}

impl Host {
    async fn start(cx: &mut AsyncApp) -> io::Result<Self> {
        let (mut child, path) = smol::unblock(spawn).await?;
        let mut host = Self {
            input: child.stdin.take().expect("piped stdin"),
            output: child.stdout.take().expect("piped stdout"),
        };
        cx.update(|cx| {
            gitcomet_ui_kit::globals::update::<Bridge, _>(cx, |bridge| bridge.child = Some(child))
        });
        // Wait for Windows to open the image before removing the temporary
        // file. The child exits on EOF even if the Linux app goes away.
        let ready = host.command(0, 0).await;
        smol::unblock(move || drop(path)).await;
        ready?;
        Ok(host)
    }

    async fn command(&mut self, a: u64, b: u64) -> io::Result<u64> {
        let mut words = [0; 16];
        words[..8].copy_from_slice(&a.to_le_bytes());
        words[8..].copy_from_slice(&b.to_le_bytes());
        smol::future::or(
            async {
                self.input.write_all(&words).await?;
                let mut reply = [0; 8];
                self.output.read_exact(&mut reply).await?;
                Ok(u64::from_le_bytes(reply))
            },
            async {
                smol::Timer::after(Duration::from_secs(2)).await;
                Err(io::ErrorKind::TimedOut.into())
            },
        )
        .await
    }

    async fn bind(
        &mut self,
        handle: AnyWindowHandle,
        windows: &mut Windows,
        cx: &mut AsyncApp,
    ) -> io::Result<Option<Binding>> {
        let id = handle.window_id();
        if let Some(&known) = windows.get(&id) {
            return Ok(Some(known));
        }
        let tag = RandomState::new().hash_one(id).max(1);
        let prefix = title_prefix(tag);
        // WSLg needs a surface commit to propagate title changes. Retry a
        // cold mapping briefly and handle the window closing mid-discovery.
        let mut result = Ok(0);
        for delay in [0, 10, 20, 40, 80, 160, 320, 500, 750] {
            if delay > 0 {
                smol::Timer::after(Duration::from_millis(delay)).await;
            }
            if (delay == 0 || delay >= 160) && set_prefix(handle, &prefix, cx).is_none() {
                return Ok(None);
            }
            result = self.command(0, tag).await;
            if !matches!(result, Ok(0)) {
                break;
            }
        }
        let _ = set_prefix(handle, "", cx);
        let hwnd = result?;
        if hwnd == 0 {
            return Ok(None);
        }
        let binding = Binding {
            hwnd,
            bound_at: cx.background_executor().now(),
            is_diff: handle.downcast::<super::PopOutView>().is_some(),
        };
        windows.insert(id, binding);
        Ok(Some(binding))
    }

    async fn transfer(
        &mut self,
        focus: Focus,
        windows: &mut Windows,
        cx: &mut AsyncApp,
    ) -> io::Result<()> {
        let Some(from) = self.bind(focus.source, windows, cx).await? else {
            return Ok(());
        };
        let Some(to) = self.bind(focus.target, windows, cx).await? else {
            return Ok(());
        };
        // A minimized target must remap before activation. RemoteApp can
        // replay the initial activation, so recheck a newly mapped pair once.
        let settle = Duration::from_millis(80);
        let newly_mapped = cx.background_executor().now() < from.bound_at.max(to.bound_at) + settle;
        for attempt in 0..3 {
            if attempt != 0 {
                cx.background_executor().timer(settle).await;
            }
            if !cx.update(|cx| focus.current(cx)) {
                break;
            }
            if self.command(from.hwnd, to.hwnd).await? != 0 && (attempt != 0 || !newly_mapped) {
                break;
            }
        }
        Ok(())
    }
}

pub(super) async fn run(receiver: Receiver<Request>, cx: &mut AsyncApp) {
    let mut windows = Windows::new();
    let mut host: Option<Host> = None;
    let mut retry_after = None;
    while let Ok(request) = receiver.recv().await {
        if receiver.is_closed() {
            break;
        }
        let focus = match request {
            Request::Forget(id) => {
                windows.remove(&id);
                if host.is_some() && !windows.values().any(|binding| binding.is_diff) {
                    host = None;
                    cx.update(|cx| {
                        gitcomet_ui_kit::globals::update::<Bridge, _>(cx, |bridge| {
                            bridge.child = None
                        })
                    });
                }
                continue;
            }
            Request::Focus(focus) => focus,
        };
        if retry_after.is_some_and(|time| cx.background_executor().now() < time) {
            continue;
        }
        for attempt in 0..2 {
            if receiver.is_closed() || !cx.update(|cx| focus.current(cx)) {
                break;
            }
            let result = async {
                let host = match &mut host {
                    Some(host) => host,
                    slot @ None => slot.insert(Host::start(cx).await?),
                };
                host.transfer(focus, &mut windows, cx).await
            }
            .await;
            let Err(err) = result else { break };
            host = None;
            cx.update(|cx| {
                gitcomet_ui_kit::globals::update::<Bridge, _>(cx, |bridge| bridge.child = None)
            });
            if attempt == 0 {
                smol::Timer::after(Duration::from_millis(150)).await;
            } else {
                eprintln!("WSLg foreground integration unavailable: {err}");
                retry_after = Some(cx.background_executor().now() + Duration::from_secs(5));
            }
        }
    }
}

#[test]
fn title_tag_matches_the_native_reader() {
    let tag = title_prefix(1 | 1 << 63);
    let units: Vec<_> = tag.encode_utf16().collect();
    assert_eq!(units.len(), 64);
    assert_eq!(units[0], 0x200c);
    assert_eq!(units[63], 0x200c);
    assert!(units[1..63].iter().all(|&unit| unit == 0x200b));
    assert!(title_prefix(2).starts_with("\u{200b}\u{200c}"));
}

//! Windows interop over a private stdio pipe. Only random window tags
//! and signed coordinates cross the boundary. The host reports moves
//! asynchronously, including while a command awaits its acknowledgement.

use super::{Bridge, Focus, Request, Watches, set_prefix};
use gitcomet_state::session::WslgWindowPosition;
use gpui::{AsyncApp, WindowId};
use smol::channel::Receiver;
use smol::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use smol::process::{Child, ChildStdin, ChildStdout, Command};
use smol::stream::StreamExt as _;
use std::io;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

/// Follow GPUI's backend selection. An inherited WAYLAND_SOCKET identifies an
/// already connected FD, so the display name cannot tell us where it leads.
pub(super) fn display_sockets() -> Option<(PathBuf, &'static Path)> {
    use std::env::var_os;
    match gpui::guess_compositor() {
        "Wayland" if var_os("WAYLAND_SOCKET").is_none() => {
            let mut socket = PathBuf::from(var_os("WAYLAND_DISPLAY")?);
            if !socket.is_absolute() {
                socket = PathBuf::from(var_os("XDG_RUNTIME_DIR")?).join(socket);
            }
            Some((socket, Path::new("/mnt/wslg/runtime-dir/wayland-0")))
        }
        "X11"
            if matches!(
                std::env::var("DISPLAY").as_deref(),
                Ok(":0" | ":0.0" | "unix:0" | "unix:0.0")
            ) =>
        {
            Some((
                "/tmp/.X11-unix/X0".into(),
                Path::new("/mnt/wslg/.X11-unix/X0"),
            ))
        }
        _ => None,
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "only called by the interop startup worker"
)]
pub(super) fn same_socket(display: &Path, wslg: &Path) -> bool {
    // Both symlinks and bind mounts are used for WSLg sockets.
    let (Ok(a), Ok(b)) = (display.metadata(), wslg.metadata()) else {
        return false;
    };
    a.file_type().is_socket() && a.dev() == b.dev() && a.ino() == b.ino()
}

struct Host {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

pub(super) fn spawn() -> io::Result<Child> {
    Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("host.ps1"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
}

impl Host {
    async fn start(mut child: Child, cx: &mut AsyncApp) -> io::Result<Self> {
        let mut host = Self {
            input: child.stdin.take().expect("piped stdin"),
            output: BufReader::new(child.stdout.take().expect("piped stdout")).lines(),
        };
        cx.update(|cx| cx.global_mut::<Bridge>().child = Some(child));
        if timeout(Duration::from_secs(5), host.line()).await? != "ready" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(host)
    }

    async fn line(&mut self) -> io::Result<String> {
        self.output
            .next()
            .await
            .unwrap_or(Err(io::ErrorKind::UnexpectedEof.into()))
    }

    async fn command(
        &mut self,
        command: &str,
        watches: &Watches,
        cx: &mut AsyncApp,
    ) -> io::Result<bool> {
        // Movement reports must not reset the deadline for a lost reply.
        timeout(Duration::from_secs(1), async {
            self.input.write_all(command.as_bytes()).await?;
            loop {
                let line = self.line().await?;
                match line.as_str() {
                    "ready" => return Ok(true),
                    "pending" => return Ok(false),
                    _ => report(&line, watches, cx),
                }
            }
        })
        .await
    }

    async fn bind(
        &mut self,
        id: WindowId,
        watches: &mut Watches,
        cx: &mut AsyncApp,
    ) -> io::Result<()> {
        let watch = &watches[&id];
        let handle = watch.handle;
        let prefix = format!("[{}] ", watch.tag);
        let mut command = format!("watch {}", watch.tag);
        if let Some(p) = watch.restore {
            command.push_str(&format!(" {} {}", p.x, p.y));
        }
        command.push('\n');
        // On a cold start WSLg may take more than a second to map the
        // first surface. Keep the host message loop responsive while we
        // wait, and refresh a tag overwritten by a workspace title change.
        let mut result = Ok(false);
        for delay in [0, 10, 20, 40, 80, 160, 320, 500, 750] {
            if delay > 0 {
                smol::Timer::after(Duration::from_millis(delay)).await;
            }
            if (delay == 0 || delay >= 160) && set_prefix(handle, &prefix, cx).is_none() {
                return Ok(());
            }
            result = self.command(&command, watches, cx).await;
            if !matches!(result, Ok(false)) {
                break;
            }
        }
        let _ = set_prefix(handle, "", cx);
        if result? {
            let watch = watches.get_mut(&id).unwrap();
            watch.bound_at = Some(cx.background_executor().now());
            watch.restore = None;
        }
        Ok(())
    }
}

async fn timeout<T>(
    duration: Duration,
    operation: impl Future<Output = io::Result<T>>,
) -> io::Result<T> {
    smol::future::or(operation, async {
        smol::Timer::after(duration).await;
        Err(io::ErrorKind::TimedOut.into())
    })
    .await
}

fn report(line: &str, watches: &Watches, cx: &mut AsyncApp) {
    let mut fields = line.split_whitespace();
    if let (Some("position"), Some(tag), Some(x), Some(y)) =
        (fields.next(), fields.next(), fields.next(), fields.next())
        && let (Ok(x), Ok(y)) = (x.parse(), y.parse())
        && let Some(watch) = watches.values().find(|w| w.tag == tag)
    {
        cx.update(|cx| (watch.on_move)(WslgWindowPosition { x, y }, cx));
    }
}

enum Event {
    Request(Request),
    Report(String),
    Disconnected,
}

async fn next_event(receiver: &Receiver<Request>, host: Option<&mut Host>) -> Option<Event> {
    let request = async { receiver.recv().await.ok().map(Event::Request) };
    let Some(host) = host else {
        return request.await;
    };
    smol::future::or(
        async {
            Some(match host.output.next().await {
                Some(Ok(line)) => Event::Report(line),
                _ => Event::Disconnected,
            })
        },
        request,
    )
    .await
}

async fn sync(
    host: &mut Option<Host>,
    first: &mut Option<io::Result<Child>>,
    watches: &mut Watches,
    focus: Option<Focus>,
    cx: &mut AsyncApp,
) -> io::Result<()> {
    let host = match host {
        Some(host) => host,
        slot @ None => {
            for watch in watches.values_mut() {
                watch.bound_at = None;
            }
            let child = match first.take() {
                Some(started) => started?,
                None => smol::unblock(spawn).await?,
            };
            slot.insert(Host::start(child, cx).await?)
        }
    };
    let unbound = watches
        .iter()
        .filter_map(|(&id, w)| w.bound_at.is_none().then_some(id))
        .collect::<Vec<_>>();
    for id in unbound {
        host.bind(id, watches, cx).await?;
    }
    if let Some(focus) = focus
        && let Some(from) = watches.get(&focus.source.window_id())
        && let Some(to) = watches.get(&focus.target.window_id())
        && let (Some(a), Some(b)) = (from.bound_at, to.bound_at)
    {
        // RemoteApp may replay the initial activation after Linux changes
        // surfaces. Transfer immediately, then recheck a newly mapped pair
        // once. The host acts only if the source is still in front.
        let settle = Duration::from_millis(80);
        let newly_mapped = cx.background_executor().now() < a.max(b) + settle;
        let command = format!("focus {} {}\n", from.tag, to.tag);
        // A minimized target must remap before activation. Never block
        // Windows move notifications or override newer input while waiting.
        for attempt in 0..3 {
            if attempt != 0 {
                cx.background_executor().timer(settle).await;
            }
            if !cx.update(|cx| focus.current(cx)) {
                break;
            }
            if host.command(&command, watches, cx).await? && (attempt != 0 || !newly_mapped) {
                break;
            }
        }
    }
    Ok(())
}

pub(super) async fn run(receiver: Receiver<Request>, first: io::Result<Child>, cx: &mut AsyncApp) {
    let mut first = Some(first);
    let mut watches = Watches::new();
    let mut host: Option<Host> = None;
    let mut retried = false;
    let mut retry_after = None;
    while let Some(event) = next_event(&receiver, host.as_mut()).await {
        if receiver.is_closed() {
            break;
        }
        let mut focus = None;
        match event {
            Event::Report(line) => {
                report(&line, &watches, cx);
                continue;
            }
            Event::Disconnected => {
                host = None;
                cx.update(|cx| cx.global_mut::<Bridge>().child = None);
                if retried {
                    continue;
                }
                retried = true;
            }
            Event::Request(request) => {
                retried = false;
                match request {
                    Request::Watch(watch) => {
                        watches.insert(watch.handle.window_id(), watch);
                    }
                    Request::Forget(id) => {
                        let Some(watch) = watches.get(&id) else {
                            continue;
                        };
                        // Keep the callback until the host has flushed the
                        // last position in a drag and acknowledged the close.
                        let result = if let Some(connected) = &mut host {
                            let command = format!("forget {}\n", watch.tag);
                            connected.command(&command, &watches, cx).await
                        } else {
                            Ok(true)
                        };
                        watches.remove(&id);
                        if !watches.is_empty() && result.is_ok() {
                            continue;
                        }
                        host = None;
                        cx.update(|cx| cx.global_mut::<Bridge>().child = None);
                    }
                    Request::Focus(request) => {
                        if !cx.update(|cx| request.current(cx)) {
                            continue;
                        }
                        focus = Some(request);
                    }
                }
            }
        }
        // Retry a transient launch failure, broken pipe or lost reply once.
        // Avoid a launch storm if interop is disabled and the user keeps
        // navigating. Still track opened and closed windows during cooldown.
        if retry_after.is_some_and(|time| cx.background_executor().now() < time) {
            continue;
        }
        while !receiver.is_closed() && !watches.is_empty() {
            if retried {
                smol::Timer::after(Duration::from_millis(150)).await;
            }
            let Err(err) = sync(&mut host, &mut first, &mut watches, focus, cx).await else {
                break;
            };
            host = None;
            cx.update(|cx| cx.global_mut::<Bridge>().child = None);
            if retried {
                eprintln!("WSLg window integration unavailable: {err}");
                retry_after = Some(cx.background_executor().now() + Duration::from_secs(5));
                break;
            }
            retried = true;
        }
    }
}

#[cfg(test)]
#[test]
fn display_must_connect_to_the_wslg_socket() {
    use std::os::unix::{fs::symlink, net::UnixListener};

    let dir = tempfile::tempdir().unwrap();
    let wslg = dir.path().join("wayland-0");
    let alias = dir.path().join("runtime-display");
    let nested = dir.path().join("wayland-1");
    let _host = UnixListener::bind(&wslg).unwrap();
    let _other = UnixListener::bind(&nested).unwrap();
    symlink(&wslg, &alias).unwrap();
    assert!(same_socket(&alias, &wslg));
    assert!(!same_socket(&nested, &wslg));
    assert!(!same_socket(&dir.path().join("missing"), &wslg));
    assert!(!same_socket(dir.path(), dir.path()));
}

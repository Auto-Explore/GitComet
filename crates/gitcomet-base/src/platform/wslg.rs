//! Identify the displays supplied by WSLg. A nested compositor or a forwarded
//! X server can inherit all the WSL environment variables.

use std::env::var_os;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

// GPUI chooses one display for the lifetime of the process. Cache the socket
// checks so neither rendering nor window movement touches the filesystem.
pub fn x11() -> bool {
    static X11: LazyLock<bool> = LazyLock::new(|| {
        matches!(
            std::env::var("DISPLAY").as_deref(),
            Ok(":0" | ":0.0" | "unix:0" | "unix:0.0")
        ) && same_socket(
            Path::new("/tmp/.X11-unix/X0"),
            Path::new("/mnt/wslg/.X11-unix/X0"),
        )
    });
    *X11
}

pub fn wayland() -> bool {
    static WAYLAND: LazyLock<bool> = LazyLock::new(|| {
        // A preconnected FD takes precedence over WAYLAND_DISPLAY.
        if var_os("WAYLAND_SOCKET").is_some() {
            return false;
        }
        let Some(display) = var_os("WAYLAND_DISPLAY").filter(|s| !s.is_empty()) else {
            return false;
        };
        let mut socket = PathBuf::from(display);
        if !socket.is_absolute() {
            let Some(runtime) = var_os("XDG_RUNTIME_DIR") else {
                return false;
            };
            socket = PathBuf::from(runtime).join(socket);
        }
        same_socket(&socket, Path::new("/mnt/wslg/runtime-dir/wayland-0"))
    });
    *WAYLAND
}

fn same_socket(display: &Path, wslg: &Path) -> bool {
    // Both symlinks and bind mounts are used for WSLg sockets.
    let (Ok(a), Ok(b)) = (display.metadata(), wslg.metadata()) else {
        return false;
    };
    a.file_type().is_socket() && a.dev() == b.dev() && a.ino() == b.ino()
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

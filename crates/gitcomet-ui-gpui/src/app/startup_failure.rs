//! Telling whoever started the app that its first window could not open. The
//! usual reason is that no graphics driver could be loaded.

use crate::launch_guard::abandon_launch;
use gitcomet_core::identity;
use std::io::IsTerminal as _;
use std::time::Duration;

/// How long a failed launch waits for the desktop to take its notification.
pub(super) const NOTIFICATION_TIMEOUT: Duration = Duration::from_secs(3);

/// Passes `err` to `notify`, then returns so that the caller can end the launch.
/// A Nix package without drivers ends it here instead: that is a matter of how
/// the app was installed, and nobody can act on a crash report about it.
pub(super) fn announce(err: &anyhow::Error, nix_without_drivers: bool, notify: impl FnOnce(&str)) {
    if nix_without_drivers {
        notify(
            "No graphics driver could be loaded. Nix packages need nixGL, or Home Manager's \
             targets.genericLinux.gpu, to use this system's GPU.",
        );
        abandon_launch(nix_without_drivers_message(err));
    }
    notify(&format!("{err:#}"));
}

fn nix_without_drivers_message(err: &anyhow::Error) -> String {
    let identity = identity::current();
    let name = identity.display_name();
    let command = identity.executable_name();
    format!(
        "no graphics driver could be loaded.\n\
         This {name} is a Nix package. Nix packages load graphics drivers from \
         /run/opengl-driver, which this system does not have. Do one of these:\n\
         - Start it through nixGL: nix run --impure github:nix-community/nixGL -- {command}\n\
         - In Home Manager, set targets.genericLinux.gpu.enable = true and run the setup \
         command it prints.\n\
         - On NixOS, set hardware.graphics.enable = true.\n\
         - Install another {name} package, which uses the system's drivers.\n\
         Cause: {err:#}"
    )
}

/// Shows `body` on the desktop: an app started from a launcher has no terminal
/// to show its error in.
pub(super) fn notify(body: &str) {
    if std::io::stderr().is_terminal() {
        return;
    }
    let identity = identity::current();
    let name = identity.display_name();
    let notification = notify_rust::Notification::new()
        .appname(name)
        .icon(identity.app_id())
        .summary(&format!("{name} could not open its window"))
        .body(body)
        // Stays until it is dismissed: it is the only trace of the launch.
        .urgency(notify_rust::Urgency::Critical)
        .finalize();
    // The process exits next, so wait for the desktop to take it, but not for a
    // notification service that is stuck.
    let (sending, sent) = std::sync::mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("startup-failure".into())
        .spawn(move || {
            let _sending = sending;
            if let Err(err) = notification.show() {
                eprintln!("Could not show the startup failure on the desktop: {err}");
            }
        });
    let _ = sent.recv_timeout(NOTIFICATION_TIMEOUT);
}

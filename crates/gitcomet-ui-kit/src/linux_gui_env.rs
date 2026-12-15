#[cfg(any(target_os = "linux", test))]
use gitcomet_base::platform::detect_is_wsl;
#[cfg(target_os = "linux")]
use gitcomet_base::platform::read_linux_osrelease;
use gpui::Decorations;

/// The window system selected when GPUI launches. A headless window has
/// no native decorations, even when a test enables live animations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinuxDisplay {
    Desktop,
    WslgX11,
    WslgWayland,
}

static DISPLAY: std::sync::OnceLock<LinuxDisplay> = std::sync::OnceLock::new();

impl LinuxDisplay {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    pub fn install() {
        DISPLAY.get_or_init(|| {
            #[cfg(target_os = "linux")]
            {
                use gitcomet_base::platform::wslg;
                match gpui::guess_compositor() {
                    "X11" if wslg::x11() => return Self::WslgX11,
                    "Wayland" if wslg::wayland() => return Self::WslgWayland,
                    _ => {}
                }
            }
            Self::Desktop
        });
    }

    pub fn current() -> Option<Self> {
        DISPLAY.get().copied()
    }

    fn suppress_frame(self, decorations: Decorations) -> bool {
        matches!(decorations, Decorations::Server) || self != Self::Desktop
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LinuxGuiEnvironment {
    pub is_wsl: bool,
    pub has_x11: bool,
    pub has_wayland: bool,
    pub has_xdg_runtime_dir: bool,
}

impl LinuxGuiEnvironment {
    #[cfg(target_os = "linux")]
    pub fn detect() -> Self {
        let osrelease = read_linux_osrelease();
        Self::from_sources(
            detect_is_wsl(
                env_has_non_empty_os(std::env::var_os("WSL_DISTRO_NAME").as_deref()),
                env_has_non_empty_os(std::env::var_os("WSL_INTEROP").as_deref()),
                osrelease.as_deref(),
            ),
            env_has_non_empty_os(std::env::var_os("DISPLAY").as_deref()),
            env_has_non_empty_os(std::env::var_os("WAYLAND_DISPLAY").as_deref()),
            env_has_non_empty_os(std::env::var_os("XDG_RUNTIME_DIR").as_deref()),
        )
    }

    #[cfg(any(target_os = "linux", test))]
    fn from_sources(
        is_wsl: bool,
        has_x11: bool,
        has_wayland: bool,
        has_xdg_runtime_dir: bool,
    ) -> Self {
        Self {
            is_wsl,
            has_x11,
            has_wayland,
            has_xdg_runtime_dir,
        }
    }

    #[cfg(any(target_os = "linux", test))]
    pub fn session_is_gui_capable(&self) -> bool {
        self.has_x11 || (self.has_wayland && self.has_xdg_runtime_dir)
    }

    pub fn should_render_custom_window_chrome(decorations: Decorations) -> bool {
        !matches!(decorations, Decorations::Server) || LinuxDisplay::current().is_none()
    }

    pub fn has_native_title_bar(window: &gpui::Window) -> bool {
        !Self::should_render_custom_window_chrome(window.window_decorations())
            && !window.is_fullscreen()
    }

    pub fn should_suppress_custom_window_frame(decorations: Decorations) -> bool {
        LinuxDisplay::current().is_some_and(|display| display.suppress_frame(decorations))
    }

    #[cfg(any(target_os = "linux", test))]
    pub fn launch_failure_message(&self) -> String {
        let name = gitcomet_base::identity::current().display_name();
        if self.is_wsl {
            if self.has_wayland && !self.has_xdg_runtime_dir && !self.has_x11 {
                return format!(
                    "WAYLAND_DISPLAY is set in this WSL environment, but XDG_RUNTIME_DIR is missing. Start {name} from a WSLg-enabled terminal or ensure the WSLg session variables are exported."
                );
            }
            return format!(
                "No GUI session detected in this WSL environment. {name} requires WSLg with WAYLAND_DISPLAY or DISPLAY set to open windows."
            );
        }

        if self.has_wayland && !self.has_xdg_runtime_dir && !self.has_x11 {
            return format!(
                "WAYLAND_DISPLAY is set, but XDG_RUNTIME_DIR is missing. Launch {name} from an active desktop session."
            );
        }

        format!(
            "No GUI session detected. {name} requires an X11 or Wayland session to open windows. Launch it from an active desktop session."
        )
    }
}

#[cfg(target_os = "linux")]
fn env_has_non_empty_os(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Tiling;

    #[test]
    fn detect_is_wsl_prefers_explicit_wsl_environment_variables() {
        assert!(detect_is_wsl(true, false, None));
        assert!(detect_is_wsl(false, true, None));
    }

    #[test]
    fn detect_is_wsl_falls_back_to_linux_osrelease() {
        assert!(detect_is_wsl(
            false,
            false,
            Some("6.6.87.2-microsoft-standard-WSL2")
        ));
        assert!(!detect_is_wsl(false, false, Some("6.8.0-generic")));
    }

    #[test]
    fn session_is_gui_capable_accepts_x11_without_xdg_runtime_dir() {
        let env = LinuxGuiEnvironment::from_sources(false, true, false, false);
        assert!(env.session_is_gui_capable());
    }

    #[test]
    fn session_is_gui_capable_requires_xdg_runtime_dir_for_wayland_only_sessions() {
        let env = LinuxGuiEnvironment::from_sources(false, false, true, false);
        assert!(!env.session_is_gui_capable());
    }

    #[test]
    fn native_captions_and_wslg_surfaces_have_no_extra_outline() {
        let client = Decorations::Client {
            tiling: Tiling::default(),
        };
        assert!(LinuxDisplay::WslgX11.suppress_frame(Decorations::Server));
        assert!(LinuxDisplay::WslgX11.suppress_frame(client));
        assert!(LinuxDisplay::WslgWayland.suppress_frame(client));
        assert!(LinuxDisplay::Desktop.suppress_frame(Decorations::Server));
        assert!(!LinuxDisplay::Desktop.suppress_frame(client));
    }

    #[test]
    fn live_animations_do_not_change_a_headless_windows_frame() {
        use crate::ui_runtime::{UiRuntime, with_override};
        for runtime in [UiRuntime::deterministic(), UiRuntime::live()] {
            with_override(runtime, || {
                for decorations in [
                    Decorations::Server,
                    Decorations::Client {
                        tiling: Tiling::default(),
                    },
                ] {
                    assert!(!LinuxGuiEnvironment::should_suppress_custom_window_frame(
                        decorations
                    ));
                }
            });
        }
    }

    #[test]
    fn launch_failure_message_mentions_wslg_for_wsl_sessions_without_display() {
        let env = LinuxGuiEnvironment::from_sources(true, false, false, false);
        let message = env.launch_failure_message();
        assert!(message.contains("WSLg"));
        assert!(message.contains("WAYLAND_DISPLAY"));
    }

    #[test]
    fn launch_failure_message_mentions_xdg_runtime_for_wayland_only_sessions() {
        let env = LinuxGuiEnvironment::from_sources(false, false, true, false);
        let message = env.launch_failure_message();
        assert!(message.contains("XDG_RUNTIME_DIR"));
    }
}

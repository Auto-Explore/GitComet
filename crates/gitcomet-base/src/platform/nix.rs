//! Whether a Nix package can load this system's graphics drivers.
//!
//! Nix programs use Nix's own dynamic linker, which never searches the
//! directories where a distribution installs its drivers. NixOS links its
//! drivers at `/run/opengl-driver` for them, as Home Manager can elsewhere;
//! nixGL names the drivers of the Nix store in environment variables instead.

use std::ffi::OsString;
use std::path::Path;

const STORE: &str = "/nix/store";
const DRIVERS: &str = "/run/opengl-driver";
/// Where nixGL's OpenGL and Vulkan wrappers name the drivers to load.
const DRIVER_VARIABLES: [&str; 4] = [
    "__EGL_VENDOR_LIBRARY_FILENAMES",
    "LIBGL_DRIVERS_PATH",
    "VK_DRIVER_FILES",
    "VK_ICD_FILENAMES",
];

/// Whether this program is a Nix package for which no graphics drivers are set
/// up. Without them, neither Vulkan nor OpenGL can start.
pub fn lacks_graphics_drivers() -> bool {
    std::env::current_exe().is_ok_and(|executable| {
        lacks_drivers(&executable, Path::new(DRIVERS), |name| {
            std::env::var_os(name)
        })
    })
}

fn lacks_drivers(
    executable: &Path,
    drivers: &Path,
    variable: impl Fn(&str) -> Option<OsString>,
) -> bool {
    executable.starts_with(STORE)
        && !drivers.exists()
        // A distribution's own paths in these variables do not help: the
        // libraries they lead to depend on others Nix's linker cannot find.
        && !DRIVER_VARIABLES
            .iter()
            .filter_map(|name| variable(name))
            .any(|value| value.to_string_lossy().contains(STORE))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKAGE: &str = "/nix/store/0wnq0zhp-gitcomet-0.4.0/bin/.gitcomet-wrapped";

    fn lacks(executable: &str, drivers: &Path, variables: &[(&str, &str)]) -> bool {
        lacks_drivers(Path::new(executable), drivers, |name| {
            variables
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.into())
        })
    }

    #[test]
    fn only_a_nix_package_without_a_driver_directory_lacks_drivers() {
        let system = tempfile::tempdir().unwrap();
        let missing = system.path().join("opengl-driver");
        assert!(lacks(PACKAGE, &missing, &[]));
        for executable in [
            "/usr/bin/gitcomet",
            "/tmp/.mount_GitComet/usr/bin/gitcomet",
            "/home/user/nix/store/gitcomet",
        ] {
            assert!(!lacks(executable, &missing, &[]), "{executable}");
        }
        assert!(!lacks(PACKAGE, system.path(), &[]));
    }

    /// Garbage collection can leave the link behind without its drivers.
    #[test]
    fn a_dangling_driver_link_provides_no_drivers() {
        let system = tempfile::tempdir().unwrap();
        let link = system.path().join("opengl-driver");
        std::os::unix::fs::symlink(system.path().join("collected"), &link).unwrap();
        assert!(lacks(PACKAGE, &link, &[]));
    }

    #[test]
    fn drivers_named_by_nixgl_count_and_the_distributions_do_not() {
        let missing = Path::new("/nonexistent/opengl-driver");
        let nixgl = "/nix/store/zm9vsqqz-mesa-25.0.5/share/glvnd/egl_vendor.d/50_mesa.json";
        for name in DRIVER_VARIABLES {
            assert!(!lacks(PACKAGE, missing, &[(name, nixgl)]), "{name}");
            let host = (name, "/usr/share/vulkan/icd.d/intel_icd.x86_64.json");
            assert!(lacks(PACKAGE, missing, &[host]), "{name}");
        }
    }
}

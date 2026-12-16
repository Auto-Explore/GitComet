//! Build the WSLg foreground bridge from source alongside the Linux app.
//! Clang can emit COFF without a Windows SDK or C runtime. Rust's bundled
//! linker also creates the two import libraries from their public exports.

use std::path::Path;
use std::process::Command;
use std::{env, fs};

pub(super) fn build(root: &Path, out: &Path) {
    const SOURCE: &str = "src/view/wslg/focus.c";
    println!("cargo:rerun-if-changed=build/wslg.rs");
    println!("cargo:rerun-if-changed={SOURCE}");
    let exe = out.join("wslg-focus.exe");
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let machine = match arch.as_str() {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        _ => return fs::write(exe, []).unwrap(),
    };
    let sysroot = Command::new(env::var_os("RUSTC").unwrap())
        .args(["--print", "sysroot"])
        .output()
        .expect("query rustc sysroot");
    let sysroot = String::from_utf8(sysroot.stdout).unwrap();
    let linker = Path::new(sysroot.trim())
        .join("lib/rustlib")
        .join(env::var_os("HOST").unwrap())
        .join("bin")
        .join(format!("rust-lld{}", env::consts::EXE_SUFFIX));
    if !linker.is_file() || Command::new("clang").arg("--version").output().is_err() {
        // Distribution toolchains may omit rust-lld. A Linux desktop
        // without Windows interop doesn't need the bridge.
        println!("cargo:warning=WSLg foreground support requires clang and rust-lld");
        return fs::write(exe, []).unwrap();
    }
    let run = |cmd: &mut Command| {
        let status = cmd.current_dir(out).status().expect("run WSLg build tool");
        assert!(status.success(), "WSLg build failed: {cmd:?}");
    };
    run(Command::new("clang")
        .arg(format!("--target={arch}-pc-windows-msvc"))
        .args(["-ffreestanding", "-Os", "-Wall", "-Werror", "-c"])
        .arg(root.join(SOURCE))
        .args(["-o", "focus.obj"]));
    let machine = format!("/machine:{machine}");
    for (lib, exports) in [
        ("kernel32", "ExitProcess GetStdHandle ReadFile WriteFile"),
        (
            "user32",
            "FindWindowExW GetWindowTextW GetClassNameW GetForegroundWindow SetForegroundWindow IsWindowVisible IsIconic ShowWindowAsync",
        ),
    ] {
        let exports = exports.replace(' ', "\n");
        fs::write(
            out.join(format!("{lib}.def")),
            format!("LIBRARY {lib}.dll\nEXPORTS\n{exports}\n"),
        )
        .unwrap();
        run(Command::new(&linker)
            .args(["-flavor", "link", "/lib", &machine])
            .arg(format!("/def:{lib}.def"))
            .arg(format!("/out:{lib}.lib")));
    }
    run(Command::new(linker).args([
        "-flavor",
        "link",
        &machine,
        "/nodefaultlib",
        "/entry:run",
        "/subsystem:windows",
        "/timestamp:0",
        "/out:wslg-focus.exe",
        "focus.obj",
        "kernel32.lib",
        "user32.lib",
    ]));
}

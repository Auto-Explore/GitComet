use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(bundled_wsl_agent)");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let release = env::var("PROFILE").as_deref() == Ok("release");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    // The release handoff verifies both binaries against the same commit.
    let revision = release.then(|| git_revision(root)).flatten();
    fs::write(
        out.join("agent-build-id"),
        revision.as_deref().unwrap_or("development"),
    )
    .unwrap();

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let packaged = root.join(".wsl-agent/agent");
    let path = if release && packaged.is_file() {
        println!("cargo:rerun-if-changed={}", packaged.display());
        packaged
    } else if let Some(path) = build_in_wsl(root, release) {
        path
    } else {
        println!(
            "cargo:warning=Could not build the Linux agent in the default WSL distribution. WSL repositories will use Linux Git without live updates."
        );
        return;
    };
    let bytes = fs::read(&path).expect("read Linux agent");
    assert!(
        (64..=64 * 1024 * 1024).contains(&bytes.len()),
        "invalid agent size"
    );
    assert_eq!(
        &bytes[..6],
        b"\x7fELF\x02\x01",
        "expected a 64-bit little-endian Linux agent"
    );
    let machine = match env::var("CARGO_CFG_TARGET_ARCH").unwrap().as_str() {
        "x86_64" => 62,
        "aarch64" => 183,
        _ => panic!("unsupported WSL agent architecture"),
    };
    assert_eq!(
        u16::from_le_bytes([bytes[18], bytes[19]]),
        machine,
        "wrong agent architecture"
    );
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        use std::fmt::Write;
        write!(&mut digest, "{byte:02x}").unwrap();
    }
    fs::write(out.join("wsl-agent"), bytes).unwrap();
    fs::write(out.join("wsl-agent.sha256"), digest).unwrap();
    println!("cargo:rustc-cfg=bundled_wsl_agent");
}

fn git_revision(root: &Path) -> Option<String> {
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(root)
            .args(args)
            .output()
            .ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    let head = git(&["rev-parse", "--verify", "HEAD"])?;
    for name in [
        "HEAD",
        &git(&["symbolic-ref", "-q", "HEAD"]).unwrap_or_default(),
    ] {
        if !name.is_empty()
            && let Some(path) = git(&["rev-parse", "--git-path", name])
        {
            println!("cargo:rerun-if-changed={}", root.join(path).display());
        }
    }
    Some(head)
}

/// Linux Cargo uses a separate target directory to avoid the outer build lock.
/// The nested build targets Linux, so it never invokes WSL recursively.
fn build_in_wsl(root: &Path, release: bool) -> Option<PathBuf> {
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "scripts/linux/build-wsl-agent.sh",
        "scripts/linux/mold-linker.sh",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(path).display());
    }
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let prefix = core.file_name()?.to_str()?.strip_suffix("-core")?;
    for name in ["agent", "base", "core", "git-gix", "state"] {
        let dir = core.with_file_name(format!("{prefix}-{name}"));
        println!(
            "cargo:rerun-if-changed={}",
            dir.join("Cargo.toml").display()
        );
        println!("cargo:rerun-if-changed={}", dir.join("src").display());
    }
    let profile = if release { "release" } else { "ci-test" };
    let status = Command::new("wsl.exe")
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .args(["--exec", "sh", "scripts/linux/build-wsl-agent.sh", profile])
        .arg(env::var("CARGO_CFG_TARGET_ARCH").ok()?)
        .status()
        .ok()?;
    status.success().then(|| {
        root.join("target/wsl-agent-build")
            .join(profile)
            .join("agent")
    })
}

use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(bundled_wsl_agent)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=GITCOMET_WSL_AGENT_IMAGE");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let Some(path) = env::var_os("GITCOMET_WSL_AGENT_IMAGE") else {
        return;
    };
    let path = PathBuf::from(path)
        .canonicalize()
        .expect("resolve Linux agent image");
    println!("cargo:rerun-if-changed={}", path.display());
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
    println!("cargo:rustc-env=WSL_IMAGE_SHA256={digest}");
    println!("cargo:rustc-env=WSL_IMAGE_PATH={}", path.display());
    println!("cargo:rustc-cfg=bundled_wsl_agent");
}

//! One stdio session is bound to one repository at launch. Only the launcher
//! knows about WSL. Bump PROTOCOL whenever a wire type changes incompatibly.
use serde::{Deserialize, Serialize};
use std::io;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

mod launch;
mod preferences;
pub use launch::{Launcher, bundled, wsl_launcher};
pub use preferences::{enabled, install_distributions, last_launch, set_enabled};

mod protocol;
pub use protocol::{
    PROTOCOL, Reply, Request, read_frame, read_handshake, read_reply, write_frame, write_handshake,
    write_reply,
};
pub const BUILD: &str = match option_env!("GITCOMET_AGENT_BUILD_ID") {
    Some(id) => id,
    None => "development",
};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    Read,
    Watch,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Open {
    pub root: PathBuf,
    pub mode: Mode,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: String,
    pub minor: u16,
    pub build: String,
    pub arch: String,
    pub capabilities: Vec<String>,
}

impl Hello {
    pub fn current() -> Self {
        Self {
            protocol: PROTOCOL.into(),
            minor: 0,
            build: BUILD.into(),
            arch: std::env::consts::ARCH.into(),
            capabilities: vec!["stats".into(), "blame".into(), "watch".into()],
        }
    }

    pub fn supports(&self, mode: &Mode) -> bool {
        let required: &[&str] = match mode {
            Mode::Read => &["stats", "blame"],
            Mode::Watch => &["watch"],
        };
        self.protocol == PROTOCOL
            && self.build == BUILD
            && self.arch == std::env::consts::ARCH
            && required
                .iter()
                .all(|cap| self.capabilities.iter().any(|c| c == cap))
    }
}

pub struct Session(pub Child);

impl Session {
    pub fn spawn(mut command: Command) -> io::Result<Self> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map(Self)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

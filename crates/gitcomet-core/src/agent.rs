//! One stdio session is bound to one repository at launch. Only the launcher
//! knows about WSL. Bump PROTOCOL whenever a wire type changes incompatibly.
use crate::domain::{BlameSource, FileStatus, UncommittedLineStats};
use crate::services::BlameLine;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

mod launch;
mod preferences;
pub use launch::{Launcher, bundled, wsl_launcher};
pub use preferences::{enabled, install_distributions, last_launch, set_enabled};

pub const PROTOCOL: &str = "repository-agent/2";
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
const LIMIT: usize = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub enum Request {
    Stats(Option<Vec<FileStatus>>),
    Blame(PathBuf, BlameSource),
}

#[derive(Serialize, Deserialize)]
pub enum Reply {
    Stats(UncommittedLineStats),
    Blame(Vec<BlameLine>),
    Unavailable,
}

pub fn write_frame(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    struct Frame(Vec<u8>);
    impl Write for Frame {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > LIMIT - self.0.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut frame = Frame(Vec::new());
    serde_json::to_writer(&mut frame, value)?;
    let bytes = frame.0;
    out.write_all(&(bytes.len() as u32).to_le_bytes())?;
    out.write_all(&bytes)?;
    out.flush()
}

pub fn read_frame<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    if len > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frames_keep_boundaries_and_reject_bad_lengths() {
        let mut bytes = vec![];
        for value in ["hello\nworld", "λ"] {
            write_frame(&mut bytes, &value).unwrap();
        }
        let mut input = bytes.as_slice();
        assert_eq!(read_frame::<String>(&mut input).unwrap(), "hello\nworld");
        assert_eq!(read_frame::<String>(&mut input).unwrap(), "λ");
        for bad in [&[255u8; 4][..], &[2, 0, 0, 0, 1], &[0, 0]] {
            assert!(read_frame::<String>(&mut &bad[..]).is_err());
        }
    }
}

//! One stdio session is bound to one repository at launch. Only the launcher
//! knows about WSL. Bump PROTOCOL whenever a wire type changes incompatibly.
use crate::domain::{BlameSource, FileStatus, UncommittedLineStats};
use crate::services::BlameLine;
use crate::wsl;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub const PROTOCOL: &str = "repository-agent/1";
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

pub fn wsl_launcher(location: &wsl::WslLocation, mode: &str) -> Option<Command> {
    let program = std::env::var("GITCOMET_WSL_AGENT").ok()?;
    if !program.starts_with('/') || wsl::git_program(location) != "git" {
        return None;
    }
    let mut command = wsl::wsl_command(&location.distro, &program);
    command.args([PROTOCOL, mode, &location.linux_path]);
    Some(command)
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

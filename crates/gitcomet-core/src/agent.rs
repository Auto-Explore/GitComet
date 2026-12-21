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

pub const PROTOCOL: &str = "repository-agent/3";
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

// Only read replies can span frames. The high bit marks a full non-final
// frame. Limit the entire message as well as each individual allocation.
const MORE: u32 = 1 << 31;
const REPLY_LIMIT: usize = 4 * LIMIT;

fn encode(value: &impl Serialize, limit: usize) -> io::Result<Vec<u8>> {
    struct Frame(Vec<u8>, usize);
    impl Write for Frame {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if data.len() > self.1 - self.0.len() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.0.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut frame = Frame(Vec::new(), limit);
    serde_json::to_writer(&mut frame, value)?;
    Ok(frame.0)
}

fn send(out: &mut impl Write, bytes: &[u8], chunk: usize) -> io::Result<()> {
    let mut parts = bytes.chunks(chunk).peekable();
    while let Some(part) = parts.next() {
        let more = if parts.peek().is_some() { MORE } else { 0 };
        out.write_all(&(part.len() as u32 | more).to_le_bytes())?;
        out.write_all(part)?;
    }
    out.flush()
}

pub fn write_frame(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    send(out, &encode(value, LIMIT)?, LIMIT)
}

pub fn write_reply(out: &mut impl Write, reply: &Reply) -> io::Result<()> {
    // Encode before writing so an oversized reply can cleanly fall back
    // without leaving a partial response or losing the persistent reader.
    match encode(reply, REPLY_LIMIT) {
        Ok(bytes) => send(out, &bytes, LIMIT),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => write_frame(out, &Reply::Unavailable),
        Err(e) => Err(e),
    }
}

pub fn read_frame<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    receive(input, LIMIT, LIMIT)
}

pub fn read_reply(input: &mut impl Read) -> io::Result<Reply> {
    receive(input, LIMIT, REPLY_LIMIT)
}

fn receive<T: DeserializeOwned>(
    input: &mut impl Read,
    chunk: usize,
    limit: usize,
) -> io::Result<T> {
    let mut bytes = Vec::new();
    loop {
        let mut header = [0; 4];
        input.read_exact(&mut header)?;
        let word = u32::from_le_bytes(header);
        let more = word & MORE != 0;
        let len = (word & !MORE) as usize;
        let start = bytes.len();
        if len == 0
            || len > chunk
            || len > limit - start
            || (more && (len != chunk || start + len == limit))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        bytes.resize(start + len, 0);
        input.read_exact(&mut bytes[start..])?;
        if !more {
            break;
        }
    }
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
    fn split_replies_preserve_utf8_and_the_next_message() {
        let value = "aλbcde";
        let mut bytes = vec![];
        send(&mut bytes, &encode(&value, 16).unwrap(), 3).unwrap();
        write_reply(&mut bytes, &Reply::Unavailable).unwrap();
        let mut input = bytes.as_slice();
        assert_eq!(receive::<String>(&mut input, 3, 9).unwrap(), value);
        assert!(matches!(read_reply(&mut input), Ok(Reply::Unavailable)));
        assert!(input.is_empty());
        assert!(receive::<String>(&mut bytes.as_slice(), 3, 6).is_err());
        assert!(receive::<String>(&mut &bytes[..8], 3, 9).is_err());
        assert!(read_frame::<String>(&mut bytes.as_slice()).is_err());
        assert_eq!(
            encode(&value, 8).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn invalid_continuations_are_rejected_before_reading_payload() {
        for header in [MORE, MORE | 1, MORE | (LIMIT as u32 + 1)] {
            let err = read_reply(&mut &header.to_le_bytes()[..]).err().unwrap();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        }
    }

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

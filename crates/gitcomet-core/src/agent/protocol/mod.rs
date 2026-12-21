//! Shared by the Windows client and Linux agent. Keep codec-specific
//! dependencies private to this module. Bump PROTOCOL on wire changes.
use crate::domain::{BlameSource, FileStatus, UncommittedLineStats};
use crate::services::BlameLine;
use serde::Deserialize;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use std::path::PathBuf;

mod codec;
mod framing;
#[cfg(test)]
mod tests;
use framing::{LIMIT, REPLY_LIMIT, receive, send};

pub const PROTOCOL: &str = "repository-agent/4";

#[derive(Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Request {
    Stats(Option<Vec<FileStatus>>),
    Blame(PathBuf, BlameSource),
}

pub enum Reply {
    Stats(UncommittedLineStats),
    Blame(Vec<BlameLine>),
    Unavailable,
}

impl Request {
    /// There is one outstanding request per pipe. A reply of the wrong
    /// kind means the stream can no longer be trusted to be in sync.
    pub fn accepts(&self, reply: &Reply) -> bool {
        match self {
            Self::Stats(_) => matches!(reply, Reply::Stats(_) | Reply::Unavailable),
            Self::Blame(..) => matches!(reply, Reply::Blame(_) | Reply::Unavailable),
        }
    }
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

// The bootstrap stays readable by the packaging checks before either
// endpoint has agreed on a binary protocol.
pub fn write_handshake(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    send(out, &serde_json::to_vec(value)?, LIMIT)
}
pub fn read_handshake<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    Ok(serde_json::from_slice(&receive(input, LIMIT)?)?)
}

pub fn write_frame(out: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    send(out, &codec::encode(value)?, LIMIT)
}
pub fn read_frame<T: DeserializeOwned>(input: &mut impl Read) -> io::Result<T> {
    codec::decode(&receive(input, LIMIT)?)
}

pub fn write_reply(out: &mut impl Write, reply: &Reply) -> io::Result<()> {
    let bytes = codec::encode_reply(reply, REPLY_LIMIT)?;
    send(out, &bytes, REPLY_LIMIT)
}
pub fn read_reply(input: &mut impl Read) -> io::Result<Reply> {
    codec::decode_reply(&receive(input, REPLY_LIMIT)?, REPLY_LIMIT)
}

//! The v4 payload format. Ordinary messages reuse domain Serde derives.
//! The last byte of a reply selects its representation. Appending it
//! avoids shifting or copying a potentially large encoded payload.
use super::{Reply, invalid};
use serde::{Serialize, de::DeserializeOwned};
use std::io;
mod blame;
mod stats;

const STATS: u8 = 0;
const BLAME_TABLE: u8 = 1;
const UNAVAILABLE: u8 = 2;

pub(super) fn encode(value: &impl Serialize) -> io::Result<Vec<u8>> {
    bitcode::serialize(value).map_err(|_| invalid())
}

pub(super) fn decode<T: DeserializeOwned>(bytes: &[u8]) -> io::Result<T> {
    bitcode::deserialize(bytes).map_err(|_| invalid())
}

pub(super) fn encode_reply(reply: &Reply, limit: usize) -> io::Result<Vec<u8>> {
    let (tag, encoded) = match reply {
        Reply::Blame(lines) => (BLAME_TABLE, blame::encode(lines, limit)),
        Reply::Stats(stats) => (STATS, encode(stats)),
        Reply::Unavailable => return Ok(vec![UNAVAILABLE]),
    };
    // Finish encoding before writing so an oversized reply can cleanly
    // fall back without losing this session.
    let mut bytes = match encoded {
        Ok(bytes) if bytes.len() < limit => bytes,
        _ => return Ok(vec![UNAVAILABLE]),
    };
    bytes.push(tag);
    Ok(bytes)
}

pub(super) fn decode_reply(bytes: &[u8], limit: usize) -> io::Result<Reply> {
    match bytes.split_last() {
        Some((&STATS, body)) => stats::decode_reply(body),
        Some((&BLAME_TABLE, body)) => blame::decode(body, limit).map(Reply::Blame),
        Some((&UNAVAILABLE, [])) => Ok(Reply::Unavailable),
        _ => Err(invalid()),
    }
}

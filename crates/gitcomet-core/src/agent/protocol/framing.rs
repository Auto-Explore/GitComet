//! Length-prefixed stdio messages. No knowledge of the payload encoding.
use super::invalid;
use std::io::{self, Read, Write};
pub(super) const LIMIT: usize = 32 * 1024 * 1024;
// Only read replies can span frames. The high bit marks a full non-final
// frame. Limit the entire message as well as each frame.
const MORE: u32 = 1 << 31;
pub(super) const REPLY_LIMIT: usize = 4 * LIMIT;

pub(super) fn send(out: &mut impl Write, bytes: &[u8], limit: usize) -> io::Result<()> {
    if bytes.is_empty() || bytes.len() > limit {
        return Err(invalid());
    }
    send_chunks(out, bytes, LIMIT)
}

fn send_chunks(out: &mut impl Write, bytes: &[u8], chunk: usize) -> io::Result<()> {
    let mut parts = bytes.chunks(chunk).peekable();
    while let Some(part) = parts.next() {
        let more = if parts.peek().is_some() { MORE } else { 0 };
        out.write_all(&(part.len() as u32 | more).to_le_bytes())?;
        out.write_all(part)?;
    }
    out.flush()
}

pub(super) fn receive(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    receive_chunks(input, LIMIT, limit)
}

fn receive_chunks(input: &mut impl Read, chunk: usize, limit: usize) -> io::Result<Vec<u8>> {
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
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_messages_preserve_boundaries() {
        let value = "aλbcde".as_bytes();
        let mut bytes = vec![];
        send_chunks(&mut bytes, value, 2).unwrap();
        send(&mut bytes, b"next", LIMIT).unwrap();
        let mut input = bytes.as_slice();
        assert_eq!(receive_chunks(&mut input, 2, 8).unwrap(), value);
        assert_eq!(receive(&mut input, LIMIT).unwrap(), b"next");
        assert!(input.is_empty());
        assert!(receive_chunks(&mut bytes.as_slice(), 2, 6).is_err());
        assert!(receive_chunks(&mut &bytes[..8], 2, 8).is_err());
        assert!(receive(&mut bytes.as_slice(), LIMIT).is_err());
        assert!(send(&mut bytes, value, 6).is_err());
    }
    #[test]
    fn rejects_bad_lengths_and_invalid_continuations() {
        for header in [0, MORE, MORE | 1, MORE | (LIMIT as u32 + 1), u32::MAX] {
            assert_eq!(
                receive(&mut &header.to_le_bytes()[..], REPLY_LIMIT)
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::InvalidData
            );
        }
        for bad in [&[2, 0, 0, 0, 1][..], &[0, 0]] {
            assert!(receive(&mut &bad[..], LIMIT).is_err());
        }
    }
}

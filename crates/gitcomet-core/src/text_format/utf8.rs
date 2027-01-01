//! Incremental UTF-8 validation. Complete characters stay in the caller's
//! buffer. Only a character split between reads needs storage here.

#[derive(Debug, Default)]
pub struct Utf8Validator {
    tail: [u8; 4],
    filled: usize,
    invalid: bool,
    #[cfg(test)]
    copied: usize,
}

enum CheckSplit {
    Prefix,
    FullCharacter,
}

impl Utf8Validator {
    /// Returns false as soon as the bytes cannot be a prefix of valid UTF-8.
    /// Once rejected, the rest of the stream cannot repair the prefix.
    pub fn feed(&mut self, chunk: &[u8]) -> bool {
        self.validate(chunk, CheckSplit::Prefix)
    }

    /// The binary sniffer needs the same final answer, but historically
    /// waits for a full split character before it stops a read early.
    pub(super) fn feed_for_detection(&mut self, chunk: &[u8]) {
        self.validate(chunk, CheckSplit::FullCharacter);
    }

    pub(super) fn rejected(&self) -> bool {
        self.invalid
    }

    fn validate(&mut self, mut chunk: &[u8], check: CheckSplit) -> bool {
        if self.invalid {
            return false;
        }
        if self.filled > 0 {
            // Only from_utf8's incomplete suffix can reach this buffer.
            let width = self.tail[0].leading_ones() as usize;
            let take = chunk.len().min(width - self.filled);
            self.carry(&chunk[..take]);
            if self.filled < width && matches!(check, CheckSplit::FullCharacter) {
                return true;
            }
            if let Err(error) = std::str::from_utf8(&self.tail[..self.filled]) {
                self.invalid = error.error_len().is_some();
                return !self.invalid;
            }
            self.filled = 0;
            chunk = &chunk[take..];
        }
        let end = encoding_rs::Encoding::utf8_valid_up_to(chunk);
        if end != chunk.len() {
            let suffix = &chunk[end..];
            match std::str::from_utf8(suffix) {
                Err(error) if error.valid_up_to() == 0 && error.error_len().is_none() => {
                    self.carry(suffix)
                }
                _ => self.invalid = true,
            }
        }
        !self.invalid
    }

    /// Check at EOF, where even an unfinished valid prefix is an error.
    pub fn is_complete(&self) -> bool {
        !self.invalid && self.filled == 0
    }

    fn carry(&mut self, bytes: &[u8]) {
        let end = self.filled + bytes.len();
        self.tail[self.filled..end].copy_from_slice(bytes);
        self.filled = end;
        #[cfg(test)]
        {
            self.copied += bytes.len();
        }
    }
}

#[cfg(test)]
#[test]
fn validation_copies_only_characters_crossing_a_read_boundary() {
    // Cycle through three 64 KiB chunks to cover 64 MiB per pass without keeping
    // both complete fixtures resident.
    const BUFFER: usize = 64 * 1024;
    let mut input = vec![b'a'; BUFFER * 3];
    for expected in [0, 2046] {
        let mut validator = Utf8Validator::default();
        for i in 0..1024 {
            let start = i % 3 * BUFFER;
            let chunk = &mut input[start..start + BUFFER];
            if i == 1023 {
                chunk[BUFFER - 1] = b'a';
            }
            assert!(validator.feed(chunk));
        }
        assert!(validator.is_complete());
        assert_eq!(validator.copied, expected);
        for sequence in input.as_chunks_mut::<3>().0 {
            sequence.copy_from_slice("€".as_bytes());
        }
    }
}

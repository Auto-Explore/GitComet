use crate::merge::{DEFAULT_MARKER_SIZE, collision_free_marker_size};

/// How long Git makes the conflict markers of a file: as its
/// `conflict-marker-size` attribute says, or seven characters.
///
/// A merge can change what the attribute says. Git writes the markers before it
/// puts the merged files in place, `.gitattributes` among them, so the markers
/// that it left in a file have the size from before the merge.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MarkerSize {
    size: usize,
    before_merge: usize,
}

impl Default for MarkerSize {
    fn default() -> Self {
        Self::of(DEFAULT_MARKER_SIZE)
    }
}

impl MarkerSize {
    fn of(size: usize) -> Self {
        Self {
            size,
            before_merge: size,
        }
    }

    /// This size in a file that had the one of `before` until a merge.
    pub fn after(self, before: Self) -> Self {
        Self {
            before_merge: before.size,
            ..self
        }
    }

    /// The size that a value of the attribute asks for. Git reads the number it
    /// starts with, and takes its default when that is not a positive one. More
    /// than 255 characters are not worth writing, but read all the same.
    pub fn from_attribute(value: &str) -> Self {
        let value = value.trim_start();
        let value = value.strip_prefix('+').unwrap_or(value);
        let end = value.find(|digit: char| !digit.is_ascii_digit());
        let size = value[..end.unwrap_or(value.len())].parse::<u8>();
        size.ok()
            .filter(|&size| size > 0)
            .map_or_else(Self::default, |size| Self::of(size.into()))
    }

    /// The size that Git gives new markers.
    pub fn get(self) -> usize {
        self.size
    }

    /// Whether a line that starts with `length` equal characters and goes on
    /// with `next` is a marker. Git writes a space and a label after them, or
    /// ends the line.
    ///
    /// Those of Git have exactly this size, or the one from before the merge.
    /// GitComet writes longer ones around a text that could be taken for them,
    /// and a tool that knows nothing of the attribute writes seven characters.
    /// Whatever is shorter is text.
    pub fn is_marker(self, length: usize, next: Option<u8>) -> bool {
        let sizes = [self.size, self.before_merge];
        let can_be = |size: usize| length == size || length >= size.max(DEFAULT_MARKER_SIZE);
        sizes.into_iter().any(can_be) && matches!(next, None | Some(b' ' | b'\t' | b'\r' | b'\n'))
    }

    /// The length of the marker that `line` starts with, if it is one.
    pub fn marker_in(self, line: &[u8], marker: u8) -> Option<usize> {
        let length = line.iter().take_while(|&&byte| byte == marker).count();
        self.is_marker(length, line.get(length).copied())
            .then_some(length)
    }

    /// How long markers around lines of `texts` have to be, so that none of
    /// those is read as one of them.
    pub fn free_of<'a>(self, texts: impl IntoIterator<Item = &'a str>) -> usize {
        let length = collision_free_marker_size(texts, self.size);
        if length == self.size {
            length
        } else {
            length.max(DEFAULT_MARKER_SIZE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attribute_is_read_as_git_reads_it() {
        for (value, size) in [
            ("3", 3),
            ("32", 32),
            ("+10", 10),
            ("12px", 12),
            ("0", 7),
            ("-3", 7),
            ("", 7),
            ("long", 7),
            ("1000", 7),
        ] {
            assert_eq!(MarkerSize::from_attribute(value).get(), size, "{value:?}");
        }
        assert_eq!(MarkerSize::default().get(), 7);
    }

    #[test]
    fn a_marker_is_as_long_as_the_file_has_them_or_longer() {
        let lengths = |size: &str| {
            let size = MarkerSize::from_attribute(size);
            let marker = |length| size.marker_in("<".repeat(length).as_bytes(), b'<');
            (0..40).filter_map(marker).collect::<Vec<_>>()
        };
        assert_eq!(lengths("7"), (7..40).collect::<Vec<_>>());
        assert_eq!(lengths("32"), (32..40).collect::<Vec<_>>());
        assert_eq!(
            lengths("3"),
            [3].into_iter().chain(7..40).collect::<Vec<_>>()
        );

        let size = MarkerSize::from_attribute("3");
        for line in ["<<<\n", "<<< HEAD\n", "<<<\r\n", "<<<\tours", "<<<"] {
            assert_eq!(size.marker_in(line.as_bytes(), b'<'), Some(3), "{line:?}");
        }
        for line in ["", "\n", "<<\n", "<<<<\n", "<<<HEAD\n", " <<<\n", ">>>\n"] {
            assert_eq!(size.marker_in(line.as_bytes(), b'<'), None, "{line:?}");
        }
    }

    #[test]
    fn markers_can_have_the_size_from_before_a_merge() {
        let [none, short, long] = ["", "3", "32"].map(MarkerSize::from_attribute);
        let marked = |size: MarkerSize, length: usize| size.is_marker(length, Some(b' '));
        for (now, before, markers, texts) in [
            (long, none, [7, 32], [3, 6]),
            (none, long, [7, 32], [3, 6]),
            (none, short, [3, 7], [4, 6]),
            (short, none, [3, 7], [4, 6]),
            (long, short, [3, 32], [4, 6]),
            // It says the same as before.
            (long, long, [32, 33], [3, 31]),
        ] {
            let size = now.after(before);
            assert_eq!(size.get(), now.get(), "new ones are as they are now");
            assert_eq!(size.free_of([""]), now.get());
            for length in markers {
                assert!(marked(size, length), "{length} is a marker in {size:?}");
            }
            for length in texts {
                assert!(!marked(size, length), "{length} is text in {size:?}");
            }
        }
        assert_eq!(long.after(long), long);
    }

    #[test]
    fn markers_are_only_longer_than_those_of_git_where_the_text_has_some() {
        for (size, text, length) in [
            ("7", "a\n======\n", 7),
            ("7", "a\n=======\n", 8),
            ("32", "a\n=======\n", 32),
            ("3", "a\n==\n", 3),
            // Four to six characters are no marker that is read back.
            ("3", "a\n===\n", 7),
            ("3", "a\n==========\n", 11),
        ] {
            let free = MarkerSize::from_attribute(size).free_of([text]);
            assert_eq!(free, length, "{size} {text:?}");
        }
    }
}

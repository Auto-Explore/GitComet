use super::{VISIBLE_EOL, hash_text_content};
use crate::view::rows::{DiffWrapMetrics, FxLruCache, new_fx_lru_cache};
use gpui::{Pixels, TextRun, TextSystem, WindowTextSystem, px};
use rustc_hash::FxHasher;
use std::cell::RefCell;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation as _;
use unicode_width::UnicodeWidthStr as _;

const MAX_PROBES_PER_CACHE: usize = 256;
const MAX_CACHED_WIDTHS: usize = 16_384;
const MAX_CACHED_BREAKS: usize = 8_192;
const MAX_CACHED_TEXT_BYTES: usize = 512;
const ASCII_PITCH_SAMPLE: &str = "i .0i .0=>fi";

#[derive(Hash, Eq, PartialEq)]
struct BreakKey {
    metrics: DiffWrapMetrics,
    fixed_prefix: usize,
    suffix_hash: u64,
}

struct CachedBreak {
    suffix: Box<str>,
    width: Pixels,
    end: usize,
    grapheme_ends: Box<[u16]>,
}

thread_local! {
    static MEASURED_WIDTHS: RefCell<FxLruCache<u64, Pixels>> =
        crate::bundled_fonts::layout_cache(new_fx_lru_cache(MAX_CACHED_WIDTHS), clear_widths);
    static MEASURED_BREAKS: RefCell<FxLruCache<BreakKey, CachedBreak>> =
        crate::bundled_fonts::layout_cache(new_fx_lru_cache(MAX_CACHED_BREAKS), clear_breaks);
}

fn clear_breaks() {
    MEASURED_BREAKS.with_borrow_mut(FxLruCache::clear);
}

fn clear_widths() {
    MEASURED_WIDTHS.with_borrow_mut(FxLruCache::clear);
}

struct EditorShaper {
    system: Arc<TextSystem>,
    cache: WindowTextSystem,
    run: TextRun,
    probes: usize,
}

impl EditorShaper {
    fn row_width(&mut self, text: &str, metrics: DiffWrapMetrics, fixed_ascii: bool) -> Pixels {
        let text = text.trim_end_matches('\n');
        if fixed_ascii {
            let prefix = fixed_prefix_len(text);
            let leading = metrics.column * prefix as f32;
            if prefix == text.len() {
                return leading;
            }
            return leading + self.width(&text[prefix..], metrics);
        }
        self.width(text, metrics)
    }

    fn width(&mut self, text: &str, metrics: DiffWrapMetrics) -> Pixels {
        let mut hasher = FxHasher::default();
        metrics.hash(&mut hasher);
        text.hash(&mut hasher);
        let key = hasher.finish();
        if let Some(width) = MEASURED_WIDTHS.with_borrow_mut(|cache| cache.get(&key).copied()) {
            return width;
        }
        let width = self.shape_width(text, metrics.font_size);
        MEASURED_WIDTHS.with_borrow_mut(|cache| cache.put(key, width));
        width
    }

    fn shape_width(&mut self, text: &str, size: Pixels) -> Pixels {
        if self.probes == MAX_PROBES_PER_CACHE {
            self.cache = WindowTextSystem::new(self.system.clone());
            self.probes = 0;
        }
        self.probes += 1;
        self.run.len = text.len();
        self.cache
            .layout_line(text, size, std::slice::from_ref(&self.run), None)
            .width
    }
}

enum Measurement {
    Editor(Box<EditorShaper>),
    #[cfg(test)]
    Cells,
}

pub(in crate::view) struct DiffTextWrapper {
    pub(in crate::view) metrics: DiffWrapMetrics,
    width: Pixels,
    columns: usize,
    fixed_ascii: bool,
    measurement: Measurement,
    ends: Vec<usize>,
}

impl DiffTextWrapper {
    pub(in crate::view) fn new(
        metrics: DiffWrapMetrics,
        width: Pixels,
        system: &Arc<TextSystem>,
        run: TextRun,
    ) -> Self {
        let mut shaper = EditorShaper {
            system: system.clone(),
            cache: WindowTextSystem::new(system.clone()),
            run,
            probes: 0,
        };
        let sample = ASCII_PITCH_SAMPLE;
        let fixed_ascii = (shaper.shape_width(sample, metrics.font_size)
            - metrics.column * sample.len() as f32)
            .abs()
            < px(0.01);
        Self {
            metrics,
            width,
            columns: metrics.columns(width),
            fixed_ascii,
            measurement: Measurement::Editor(Box::new(shaper)),
            ends: Vec::new(),
        }
    }

    #[cfg(test)]
    pub(in crate::view) fn clear_width_cache() {
        clear_widths();
        clear_breaks();
    }

    #[cfg(test)]
    pub(in crate::view) fn width_cache_misses() -> u64 {
        MEASURED_WIDTHS.with_borrow(|cache| cache.metrics().misses)
    }

    #[cfg(test)]
    pub(in crate::view) fn monospace(tab_width: usize, columns: usize) -> Self {
        Self {
            metrics: DiffWrapMetrics::monospace(tab_width),
            width: px(columns as f32),
            columns: columns.max(1),
            fixed_ascii: true,
            measurement: Measurement::Cells,
            ends: Vec::new(),
        }
    }

    pub(in crate::view) fn ranges<'a>(
        &'a mut self,
        text: &'a str,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        self.ranges_with(text, Self::cached_prefix)
    }

    #[cfg(test)]
    pub(in crate::view) fn measured_ranges<'a>(
        &'a mut self,
        text: &'a str,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        self.ranges_with(text, Self::measured_prefix)
    }

    fn ranges_with<'a>(
        &'a mut self,
        text: &'a str,
        prefix: impl Fn(&mut Self, &str) -> usize + 'a,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let fixed = self.fixed_ascii && printable_ascii_len(text) == text.len();
        let mut next = Some(0);
        std::iter::from_fn(move || {
            let start = next?;
            let rest = &text[start..];
            let len = if fixed {
                fixed_ascii_prefix(rest.as_bytes(), self.columns)
            } else if rest.is_empty() {
                0
            } else {
                prefix(self, rest)
            };
            let end = start + len;
            next = (end < text.len()).then_some(end);
            Some(start..end)
        })
    }

    fn width_of(&mut self, text: &str) -> Pixels {
        match &mut self.measurement {
            Measurement::Editor(shaper) => shaper.row_width(text, self.metrics, self.fixed_ascii),
            #[cfg(test)]
            Measurement::Cells => cell_width(text, self.metrics.tab_width),
        }
    }

    fn cached_prefix(&mut self, text: &str) -> usize {
        if text.len() > MAX_CACHED_TEXT_BYTES {
            return self.measured_prefix(text);
        }
        let fixed_prefix = if self.fixed_ascii {
            fixed_prefix_len(text)
        } else {
            0
        };
        if fixed_prefix == text.len() {
            return fixed_ascii_prefix(text.as_bytes(), self.columns);
        }
        let suffix = &text[fixed_prefix..];
        let key = BreakKey {
            metrics: self.metrics,
            fixed_prefix,
            suffix_hash: hash_text_content(suffix),
        };
        self.ends.clear();
        if let Some(end) = MEASURED_BREAKS.with_borrow_mut(|cache| {
            let entry = cache.get(&key)?;
            if entry.suffix.as_ref() != suffix {
                return None;
            }
            if entry.width == self.width {
                return Some(entry.end);
            }
            self.ends
                .extend(entry.grapheme_ends.iter().map(|&end| usize::from(end)));
            None
        }) {
            return end;
        }
        let end = self.measure_from_boundaries(text);
        if end > fixed_prefix {
            let entry = CachedBreak {
                suffix: suffix.into(),
                width: self.width,
                end,
                grapheme_ends: self.ends.iter().map(|&end| end as u16).collect(),
            };
            MEASURED_BREAKS.with_borrow_mut(|cache| cache.put(key, entry));
        }
        end
    }

    fn measured_prefix(&mut self, text: &str) -> usize {
        self.ends.clear();
        self.measure_from_boundaries(text)
    }

    // Estimate a fit from the editor pitch, then narrow the search between
    // the longest fitting prefix and the shortest overflowing one. Only
    // grapheme boundaries are candidates, even when one cluster is too wide.
    fn measure_from_boundaries(&mut self, text: &str) -> usize {
        let start = self.ends.last().copied().unwrap_or(0);
        let mut clusters = text[start..].grapheme_indices(true);
        let mut done = start == text.len() || text[..start].ends_with('\n');
        let mut count = self.columns;
        let mut fit = 0;
        let mut over = usize::MAX;
        let mut probes = 0;
        loop {
            while self.ends.len() < count && !done {
                let (offset, cluster) = clusters.next().unwrap();
                let end = start + offset + cluster.len();
                self.ends.push(end);
                done = end == text.len() || cluster.ends_with('\n');
            }
            count = count.min(self.ends.len());
            let end = self.ends[count - 1];
            let width = self.width_of(&text[..end]);
            if width <= self.width {
                fit = count;
                if done && count == self.ends.len() {
                    return end;
                }
            } else {
                over = count;
            }
            if fit + 1 == over {
                break;
            }
            probes += 1;
            count = if probes <= 2 && width > px(0.0) {
                let estimate = (count as f32 * f32::from(self.width) / f32::from(width)) as usize;
                estimate.clamp(fit + 1, (over - 1).min(count.saturating_mul(2)))
            } else if over == usize::MAX {
                count.saturating_mul(2)
            } else {
                fit.midpoint(over)
            };
        }
        if fit == 0 {
            return self.ends[0];
        }
        let end = self.ends[fit - 1];
        let boundary = self.word_boundary(text, fit);
        if boundary != end && self.width_of(&text[..boundary]) <= self.width {
            return boundary;
        }
        end
    }

    fn word_boundary(&self, text: &str, fit: usize) -> usize {
        let end = self.ends[fit - 1];
        if is_break(&text[end..self.ends[fit]]) || text[end..].starts_with(VISIBLE_EOL) {
            return end;
        }
        for i in (0..fit).rev() {
            let boundary = self.ends[i];
            let start = if i == 0 { 0 } else { self.ends[i - 1] };
            if is_break(&text[start..boundary]) {
                return boundary;
            }
        }
        end
    }
}

fn fixed_prefix_len(text: &str) -> usize {
    let ascii = printable_ascii_len(text);
    if ascii == text.len() {
        ascii
    } else {
        memchr::memrchr(b' ', &text.as_bytes()[..ascii]).unwrap_or(0)
    }
}

fn printable_ascii_len(text: &str) -> usize {
    text.bytes()
        .position(|b| b.wrapping_sub(b' ') > b'~' - b' ')
        .unwrap_or(text.len())
}

#[cfg(test)]
fn cell_width(text: &str, tab_width: usize) -> Pixels {
    let mut column = 0;
    let mut cells = 0;
    for cluster in text.graphemes(true) {
        if cluster == "\t" {
            let span = crate::view::tab_width::char_columns(tab_width, '\t', column);
            column += span;
            cells += span;
        } else {
            column += cluster.chars().count();
            cells += cluster.width().max(usize::from(cluster == "\n"));
        }
    }
    px(cells as f32)
}

fn is_break(cluster: &str) -> bool {
    cluster.starts_with(char::is_whitespace) || cluster.width() == 2
}

fn fixed_ascii_prefix(bytes: &[u8], columns: usize) -> usize {
    if bytes.len() <= columns {
        return bytes.len();
    }
    if bytes[columns] == b' ' {
        return columns;
    }
    memchr::memrchr(b' ', &bytes[..columns]).map_or(columns, |space| space + 1)
}

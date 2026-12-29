use super::VISIBLE_EOL;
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
const ASCII_PITCH_SAMPLE: &str = "i .0i .0=>fi";

thread_local! {
    static MEASURED_WIDTHS: RefCell<FxLruCache<u64, Pixels>> =
        crate::bundled_fonts::layout_cache(new_fx_lru_cache(MAX_CACHED_WIDTHS), clear_widths);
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
            let ascii = printable_ascii_len(text);
            if ascii == text.len() {
                return metrics.column * ascii as f32;
            }
            if let Some(space) = text[..ascii].rfind(' ') {
                return metrics.column * space as f32 + self.width(&text[space..], metrics);
            }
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
            .layout_line(text, size, std::slice::from_ref(&self.run))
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
                self.measured_prefix(rest)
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

    fn measured_prefix(&mut self, text: &str) -> usize {
        self.ends.clear();
        let mut clusters = text.grapheme_indices(true);
        let mut done = false;
        let mut count = self.columns;
        let mut fit = 0;
        let mut over = usize::MAX;
        let mut probes = 0;
        loop {
            while self.ends.len() < count && !done {
                let (offset, cluster) = clusters.next().unwrap();
                let end = offset + cluster.len();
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
        if !is_break(&text[end..self.ends[fit]]) && !text[end..].starts_with(VISIBLE_EOL) {
            for i in (0..fit).rev() {
                let boundary = self.ends[i];
                let start = if i == 0 { 0 } else { self.ends[i - 1] };
                if is_break(&text[start..boundary]) {
                    if boundary == end || self.width_of(&text[..boundary]) <= self.width {
                        return boundary;
                    }
                    break;
                }
            }
        }
        end
    }
}

fn printable_ascii_len(text: &str) -> usize {
    text.bytes()
        .position(|b| !(b' '..=b'~').contains(&b))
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
    bytes[..columns]
        .iter()
        .rposition(|b| *b == b' ')
        .map_or(columns, |space| space + 1)
}

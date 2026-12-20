use super::{DiffStreamView, DiffViewport, Selection, StreamBody, geometry};
use gpui::{App, Context, Pixels, px};

impl DiffStreamView {
    pub(in crate::view) fn capture_viewport(&self, cx: &App) -> Option<DiffViewport> {
        if let Some(saved) = &self.history {
            return Some((**saved).clone());
        }
        let (pitch, ..) = self.dimensions?;
        let top = self.scroll.top();
        // A short final file may be active even with the previous file
        // still visible above its heading. Keep that signed distance.
        let ix = self.viewed_section();
        let section = self.sections.get(ix)?;
        let into = top - *self.tops.get(ix)?;
        let target = section.entry.target.clone();
        let pane = section.renderer().map(|renderer| renderer.read(cx));
        let mut saved = match pane
            .filter(|pane| into >= px(0.) && pane.rendered_diff_target() == Some(&target))
        {
            Some(pane) => pane.capture_columns(target, Some((into, pitch))),
            None => DiffViewport::stream_offset(target, into),
        };
        saved.expanded = self.shown.contains(&section.entry.key);
        let visible = self.visible_at(top, top + self.scroll.handle().bounds().size.height);
        saved.blame_files = self.sections[visible]
            .iter()
            .filter(|section| section.display.shows_blame())
            .map(|section| section.entry.target.clone())
            .collect();
        Some(saved)
    }

    pub(in crate::view) fn restore_viewport(
        &mut self,
        saved: DiffViewport,
        cx: &mut Context<Self>,
    ) {
        let Some((_, section)) = self.section_showing(&saved.target) else {
            return;
        };
        let key = section.entry.key.clone();
        if saved.expanded
            && section.entry.body == StreamBody::Deferred
            && self.shown.insert(key.clone())
        {
            self.dimensions = None;
        }
        for target in &saved.blame_files {
            if let Some((ix, section)) = self.section_showing(target)
                && section.display.annotate.is_none()
            {
                let section = &mut self.sections[ix];
                section.display.annotate = Some(true);
                section.forget_measurement();
                self.dimensions = None;
            }
        }
        self.cancel_navigation();
        self.follow_end = false;
        self.reveal = Some(key);
        self.history = Some(Box::new(saved));
        cx.notify();
    }

    /// First reveal the section using estimated heights so it can load in the
    /// usual visible range. Only its measured rows can resolve a source line.
    pub(super) fn place_history_anchor(
        &mut self,
        tops: &[Pixels],
        pitch: Pixels,
        cx: &App,
    ) -> bool {
        if self.reveal.is_some() || self.listed.is_none() {
            return false;
        }
        let Some(saved) = self.history.as_ref() else {
            return false;
        };
        let Some((ix, section)) = self.section_showing(&saved.target) else {
            self.history = None;
            self.selection = Selection::FollowViewport;
            return false;
        };
        let pane = section.renderer().map(|renderer| renderer.read(cx));
        if self.placeholder(section).is_none()
            && !section.display.uses_media_viewport()
            && (section.measured.is_none()
                || pane.is_none_or(|pane| section.measurement_pending(pane)))
        {
            return false;
        }
        let max = (tops[ix + 1] - tops[ix] - px(1.)).max(px(0.));
        let before = (self.scroll.handle().bounds().size.height - pitch).max(px(0.));
        let into = saved
            .restore_section_offset(pitch, pane)
            .clamp(-before, max);
        self.anchor = Some(geometry::Anchor::at(None, section, into, pitch, cx));
        self.history = None;
        self.selection = Selection::FollowViewport;
        true
    }
}

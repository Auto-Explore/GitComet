use crate::view::DiffWhitespaceMode;
use crate::view::panes::diff::DiffRenderer;
use crate::view::panes::diff::helpers::state::DiffEngineOverride;
use gitcomet_core::diff_engine::{DiffEngine, DiffEngineFallback, DiffEngineStatus};
use gpui::SharedString;

impl DiffRenderer {
    pub(in crate::view) fn effective_diff_engine(&self) -> DiffEngine {
        self.diff_engine_override()
            .unwrap_or(self.diff_engine_default)
    }

    pub(in crate::view) fn diff_engine_override(&self) -> Option<DiffEngine> {
        self.diff_engine_override.map(|chosen| chosen.engine)
    }

    pub(in crate::view) fn structural_diff_active(&self) -> bool {
        matches!(self.diff_engine_status, DiffEngineStatus::Difftastic { .. })
    }

    pub(in crate::view) fn set_diff_engine_override(
        &mut self,
        engine: Option<DiffEngine>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_engine_override() == engine {
            // Chosen again: it outlives a close still on its way.
            if let Some(chosen) = &mut self.diff_engine_override {
                chosen.ends_with_target = false;
            }
            return;
        }
        self.end_diff_engine_override(cx);
        self.diff_engine_override = engine.map(DiffEngineOverride::new);
        self.refresh_diff_engine(cx);
    }

    /// "Show line changes": the line engine with whitespace shown until its
    /// override ends.
    pub(in crate::view) fn show_line_changes(&mut self, cx: &mut gpui::Context<Self>) {
        self.end_diff_engine_override(cx);
        self.diff_engine_override = Some(DiffEngineOverride {
            restores_whitespace: Some(self.diff_whitespace_mode),
            ..DiffEngineOverride::new(DiffEngine::LineByLine)
        });
        self.set_diff_whitespace_mode(DiffWhitespaceMode::Show, cx);
        self.refresh_diff_engine(cx);
    }

    /// A whitespace mode the user picked, which an ending override must not
    /// undo.
    pub(in crate::view) fn choose_diff_whitespace_mode(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(chosen) = &mut self.diff_engine_override {
            chosen.restores_whitespace = None;
        }
        self.set_diff_whitespace_mode(next, cx);
    }

    /// The whitespace mode of another pane, which comes back once an override
    /// ends that shows whitespace.
    pub(in crate::view) fn follow_diff_whitespace_mode(
        &mut self,
        next: DiffWhitespaceMode,
        cx: &mut gpui::Context<Self>,
    ) {
        let chosen = self.diff_engine_override.as_mut();
        match chosen.and_then(|chosen| chosen.restores_whitespace.as_mut()) {
            Some(restored) => *restored = next,
            None => self.set_diff_whitespace_mode(next, cx),
        }
    }

    /// Drops the override, restoring the whitespace mode it replaced; the
    /// caller rebuilds.
    fn end_diff_engine_override(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(mode) = self
            .diff_engine_override
            .take()
            .and_then(|chosen| chosen.restores_whitespace)
        {
            self.set_diff_whitespace_mode(mode, cx);
        }
    }

    /// Closing the viewer: its override ends with the target, in
    /// [`Self::end_override_of_closed_viewer`].
    pub(in crate::view) fn end_diff_engine_override_with_target(&mut self) {
        if let Some(chosen) = &mut self.diff_engine_override {
            chosen.ends_with_target = true;
        }
    }

    /// The rendered target changed. Nothing is left to rebuild with the closed
    /// viewer's engine, so its override ends without a refresh.
    pub(in crate::view) fn end_override_of_closed_viewer(&mut self, cx: &mut gpui::Context<Self>) {
        if self
            .diff_engine_override
            .is_some_and(|chosen| chosen.ends_with_target)
        {
            self.end_diff_engine_override(cx);
        }
    }

    pub(in crate::view) fn set_diff_engine_default(
        &mut self,
        engine: DiffEngine,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.diff_engine_default == engine {
            return;
        }
        self.diff_engine_default = engine;
        if self.diff_engine_override.is_none() {
            self.refresh_diff_engine(cx);
        }
    }

    fn refresh_diff_engine(&mut self, cx: &mut gpui::Context<Self>) {
        self.diff_engine_anchor = self.hosted_scroll_anchor();
        self.file_diff_cancellation.cancel();
        self.file_diff_cache_rev = 0;
        self.reset_file_diff_cache_data();
        self.clear_diff_text_selection_span();
        self.clear_diff_text_style_caches();
        self.ensure_file_diff_cache(cx);
        self.diff_search_recompute_matches();
        cx.notify();
    }

    /// What is simpler in the merge on screen than people asked for, and why:
    /// the words that are marked, and the colours of a very long text.
    pub(in crate::view) fn merge_notice(&self, cx: &gpui::App) -> Option<SharedString> {
        let is_shown =
            self.comparison_pane().is_none() && !self.is_conflict_rendered_preview_active();
        let merge = self.merge_view().filter(|_| is_shown)?.read(cx);
        let highlighting = merge
            .highlights_line_by_line(cx)
            .then(|| "Simpler syntax highlighting · File is longer than 8 MiB".into());
        match (merge.difftastic_fallback(), highlighting) {
            (Some(words), Some(highlighting)) => Some(format!("{words}\n{highlighting}").into()),
            (words, highlighting) => words.or(highlighting),
        }
    }

    /// What the notice above the diff says.
    pub(in crate::view) fn diff_engine_notice(&self) -> EngineNotice {
        if self.effective_diff_engine() == DiffEngine::LineByLine {
            return EngineNotice::Name("Line by line".into());
        }
        match self.diff_engine_status {
            DiffEngineStatus::Difftastic {
                syntactic_changes: false,
                text_differs: true,
            } => EngineNotice::Explained("Difftastic · No syntactic changes; text differs".into()),
            DiffEngineStatus::Difftastic { .. } => EngineNotice::Name("Difftastic".into()),
            DiffEngineStatus::Fallback(reason) => {
                EngineNotice::Explained(format!("Line by line · {}", reason.label()).into())
            }
            DiffEngineStatus::LineByLine if self.file_diff_cache_inflight.is_some() => {
                EngineNotice::Name("Difftastic · Comparing…".into())
            }
            DiffEngineStatus::LineByLine => EngineNotice::Explained(
                format!(
                    "Line by line · {}",
                    DiffEngineFallback::MissingSources.label()
                )
                .into(),
            ),
        }
    }
}

/// The notice above a diff: the engine's name alone, or why the diff looks as
/// it does.
pub(in crate::view) enum EngineNotice {
    Name(SharedString),
    Explained(SharedString),
}

impl EngineNotice {
    pub(in crate::view) fn text(&self) -> SharedString {
        match self {
            Self::Name(text) | Self::Explained(text) => text.clone(),
        }
    }
}

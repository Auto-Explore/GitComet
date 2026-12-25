use super::row_gaps::RowGaps;
use super::state::*;
use super::*;
use palette::IntoColor as _;

impl TextInput {
    /// A one-line field with default options and this placeholder.
    pub fn single_line(placeholder: impl Into<SharedString>, cx: &mut App) -> Entity<Self> {
        let options = TextInputOptions {
            placeholder: placeholder.into(),
            ..Default::default()
        };
        cx.new(|cx| Self::new(options, cx))
    }

    pub fn new(options: TextInputOptions, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx
            .focus_handle()
            .tab_index(options.tab_index)
            .tab_stop(is_tab_stop(options.read_only, &options.chrome, options.tab));
        let selection_owner_observer = crate::text_selection_owner::observe(cx, |this, cx| {
            this.clear_selection_on_ownership_loss(cx);
        });
        Self {
            focus_handle,
            text_size: options
                .text_size
                .filter(|size| size.is_finite() && *size > 0.0),
            secondary_text: options.secondary_text,
            probe_action: 0,
            content: TextModel::new(),
            placeholder: options.placeholder,
            commit_message: false,
            text_colors: None,
            leading_icon: options.leading_icon,
            multiline: options.multiline,
            read_only: options.read_only,
            read_only_reason: None,
            chrome: options.chrome,
            invalid: false,
            display_text: false,
            soft_wrap: options.soft_wrap,
            min_lines: options.min_lines,
            display_truncation: None,
            masked: false,
            tab: options.tab,
            line_ending: if cfg!(windows) { "\r\n" } else { "\n" },
            tab_size: TEXT_INPUT_WRAP_TAB_STOP_COLUMNS,
            hard_wrap_column: None,
            guide_column: None,
            reveal_whitespace: false,
            style: TextInputStyle::from_theme(AppTheme::gitcomet_dark()),
            line_height_override: None,
            appearance_metrics: crate::appearance::current(cx),
            font: TextInputFont::Ui,
            editor_line_height: px(20.0),
            vertical_padding_override: None,
            scroll_max_height: None,
            highlight: HighlightState::new(),
            layout: LayoutState::new(),
            wrap: WrapState::new(),
            row_gaps: RowGaps::default(),
            content_width_cache: None,
            selection: SelectionState::new(),
            interaction: InteractionState::new(),
            protected_ranges: Arc::from([]),
            selection_owner: Default::default(),
            _selection_owner_observer: selection_owner_observer,
        }
    }

    pub fn with_text_colors(mut self, text_and_placeholder: fn(AppTheme) -> (Rgba, Rgba)) -> Self {
        self.text_colors = Some(text_and_placeholder);
        self
    }

    pub fn text(&self) -> &str {
        self.content.as_ref()
    }

    pub fn text_snapshot(&self) -> TextModelSnapshot {
        self.content.snapshot()
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn theme_for_test(&self) -> AppTheme {
        self.style.menu_theme
    }

    /// Restyles the input for its window's theme, so shaped lines drawn with
    /// the old colours are not reused.
    pub(super) fn sync_theme(&mut self, cx: &App) {
        let theme = AppTheme::current(cx);
        let mut style = TextInputStyle::from_theme(theme);
        if let Some(colors) = self.text_colors {
            let (text, placeholder) = colors(theme);
            style.text = text.into_color();
            style.placeholder = placeholder.into_color();
        } else if self.secondary_text {
            style.text = theme.colors.foreground.secondary.into_color();
        }
        let fonts = crate::bundled_fonts::FontGeneration::current();
        if self.style != style || self.layout.font_generation != fonts {
            self.style = style;
            self.layout.font_generation = fonts;
            self.bump_shape_style_epoch();
        }
    }

    /// The colour the text draws in: the placeholder's when empty, the
    /// surrounding text's for a display label, the input's own otherwise.
    pub(super) fn text_color(&self, empty: bool, inherited: gpui::Hsla) -> gpui::Hsla {
        if empty {
            self.style.placeholder
        } else if self.display_text {
            inherited
        } else {
            self.style.text
        }
    }

    pub fn set_chrome(&mut self, chrome: TextInputChrome, cx: &mut Context<Self>) {
        if self.chrome == chrome {
            return;
        }
        self.chrome = chrome;
        self.sync_tab_stop();
        self.invalidate_layout_caches();
        cx.notify();
    }

    /// Marks the value as one the form refuses.
    pub fn set_invalid(&mut self, invalid: bool, cx: &mut Context<Self>) {
        if self.invalid == invalid {
            return;
        }
        self.invalid = invalid;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    pub fn set_leading_icon(&mut self, leading_icon: Option<&'static str>, cx: &mut Context<Self>) {
        if self.leading_icon == leading_icon {
            return;
        }
        self.leading_icon = leading_icon;
        self.invalidate_layout_caches();
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_text_color(&self) -> gpui::Hsla {
        self.style.text
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn debug_displayed_single_line(&self) -> Option<&str> {
        match self.layout.last.as_ref()? {
            TextInputLayout::TruncatedSingleLine(line) => Some(line.display_text.as_ref()),
            _ => None,
        }
    }

    /// Opt into label typography without changing the defaults for form inputs.
    pub fn set_display_text(&mut self, cx: &mut Context<Self>) {
        assert!(self.read_only && self.chrome == TextInputChrome::None);
        self.display_text = true;
        cx.notify();
    }

    pub fn set_line_height(&mut self, line_height: Option<Pixels>, cx: &mut Context<Self>) {
        if self.line_height_override == line_height {
            return;
        }
        self.line_height_override = line_height;
        cx.notify();
    }

    /// `padding` is in design px, so it follows the UI zoom.
    pub fn set_vertical_padding(&mut self, padding: Option<f32>, cx: &mut Context<Self>) {
        if self.vertical_padding_override == padding {
            return;
        }
        self.vertical_padding_override = padding;
        cx.notify();
    }

    pub fn set_editor_font(&mut self, cx: &mut Context<Self>) {
        self.set_font(TextInputFont::Editor, cx);
    }

    pub fn set_monospace_font(&mut self, cx: &mut Context<Self>) {
        self.set_font(TextInputFont::Monospace, cx);
    }

    fn set_font(&mut self, font: TextInputFont, cx: &mut Context<Self>) {
        if self.font == font {
            return;
        }
        self.font = font;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn font(&self) -> TextInputFont {
        self.font
    }

    pub(super) fn effective_line_height(&self, window: &Window) -> Pixels {
        if let Some(size) = self.text_size {
            return self
                .line_height_override
                .unwrap_or_else(|| crate::ui_scale::design_px_from_window(size * 1.5, window));
        }
        if self.display_text {
            return window.line_height();
        }
        if self.font == TextInputFont::Editor {
            return self.editor_line_height;
        }
        let line_height = self
            .line_height_override
            .unwrap_or_else(|| window.line_height());
        line_height.max(crate::ui_scale::design_px_from_window(
            self.appearance_metrics.ui_text(20.0),
            window,
        ))
    }

    /// The explicit line height set by `set_line_height`, if any. Tests use it to
    /// assert a separate line-number gutter advances at the same rate as the buffer.
    #[cfg(any(test, feature = "test-support"))]
    pub fn line_height_override(&self) -> Option<Pixels> {
        self.line_height_override
    }

    /// What the input shows while it is empty.
    pub fn placeholder(&self) -> &str {
        &self.placeholder
    }

    /// Shows `placeholder` from now on while the input is empty.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        if self.placeholder == placeholder {
            return;
        }
        self.placeholder = placeholder;
        // The empty input shapes the placeholder into its cached layout.
        self.invalidate_layout_caches();
        cx.notify();
    }

    pub fn take_enter_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.enter_pressed)
    }

    pub fn take_escape_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.escape_pressed)
    }

    pub fn clear_transient_key_presses(&mut self) {
        self.interaction.enter_pressed = false;
        self.interaction.escape_pressed = false;
        self.interaction.arrow_up_pressed = false;
        self.interaction.arrow_left_at_start_pressed = false;
        self.interaction.arrow_right_at_end_pressed = false;
        self.interaction.document_home_pressed = false;
        self.interaction.document_end_pressed = false;
        self.interaction.page_up_pressed = false;
        self.interaction.page_down_pressed = false;

        self.interaction.arrow_down_pressed = false;
        self.interaction.tab_pressed = false;
        self.interaction.shift_tab_pressed = false;
        self.interaction.backspace_at_start_pressed = false;
        self.interaction.arrow_up_at_top_pressed = false;
        self.interaction.paste_overflow = None;
    }

    pub fn take_arrow_up_at_top_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.arrow_up_at_top_pressed)
    }

    pub fn take_backspace_at_start_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.backspace_at_start_pressed)
    }

    pub fn set_reports_paste_overflow(&mut self, reports: bool) {
        self.interaction.reports_paste_overflow = reports;
    }

    /// The lines after the first of a paste into a single-line input that
    /// reports paste overflow.
    pub fn take_paste_overflow(&mut self) -> Option<String> {
        self.interaction.paste_overflow.take()
    }

    pub fn take_document_home_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.document_home_pressed)
    }

    pub fn take_document_end_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.document_end_pressed)
    }

    pub fn take_page_up_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.page_up_pressed)
    }

    pub fn take_page_down_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.page_down_pressed)
    }

    pub fn take_arrow_up_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.arrow_up_pressed)
    }

    pub fn take_arrow_left_at_start_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.arrow_left_at_start_pressed)
    }

    pub fn take_arrow_right_at_end_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.arrow_right_at_end_pressed)
    }

    pub fn take_arrow_down_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.arrow_down_pressed)
    }

    /// What Tab and Shift-Tab do while the input has focus.
    pub fn set_tab(&mut self, tab: TextInputTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.sync_tab_stop();
            // The key context carries the setting, so the next frame must
            // rebuild it.
            cx.notify();
        }
    }

    /// Whether the input answers Tab itself. An editor that cannot be typed
    /// into has no use for it, and lets it move focus.
    pub(super) fn keeps_tab(&self) -> bool {
        match self.tab {
            TextInputTab::MoveFocus => false,
            TextInputTab::Report => true,
            TextInputTab::Insert => !self.read_only,
        }
    }

    /// Whether Tab stops at the input. Selectable text (read-only, without
    /// chrome) is not a field: Tab passes over it, as a browser passes over
    /// text on a page. A code editor is one even while it shows a file that
    /// cannot be edited, so its text stays reachable for selecting.
    fn sync_tab_stop(&mut self) {
        let tab_stop = is_tab_stop(self.read_only, &self.chrome, self.tab);
        if self.focus_handle.tab_stop != tab_stop {
            self.focus_handle = self.focus_handle.clone().tab_stop(tab_stop);
        }
    }

    /// Set while Tab is [`TextInputTab::Report`]ed, until taken.
    pub fn take_tab_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.tab_pressed)
    }

    pub fn take_shift_tab_pressed(&mut self) -> bool {
        std::mem::take(&mut self.interaction.shift_tab_pressed)
    }

    pub fn set_submit_on_enter(&mut self, submit_on_enter: bool) {
        self.interaction.submit_on_enter = submit_on_enter;
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn set_read_only(&mut self, read_only: bool, cx: &mut Context<Self>) {
        self.update_read_only(read_only, None, cx);
    }

    pub fn set_edit_disabled_reason(
        &mut self,
        reason: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        self.update_read_only(reason.is_some(), reason, cx);
    }

    fn update_read_only(
        &mut self,
        read_only: bool,
        reason: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if self.read_only == read_only && self.read_only_reason == reason {
            return;
        }
        self.read_only = read_only;
        self.read_only_reason = reason;
        self.sync_tab_stop();
        if !self.read_only && self.display_truncation.is_some() {
            self.display_truncation = None;
            self.invalidate_layout_caches();
        }
        cx.notify();
    }

    pub fn set_display_truncation(
        &mut self,
        display_truncation: Option<TextTruncationProfile>,
        cx: &mut Context<Self>,
    ) {
        debug_assert!(
            display_truncation.is_none() || (self.read_only && !self.multiline),
            "display truncation is only supported for single-line read-only text inputs"
        );
        let next = display_truncation.filter(|_| self.read_only && !self.multiline);
        if self.display_truncation == next {
            return;
        }
        self.display_truncation = next;
        self.layout.scroll_x = px(0.0);
        self.invalidate_layout_caches();
        cx.notify();
    }

    pub fn set_suppress_right_click(&mut self, suppress: bool) {
        self.interaction.suppress_right_click = suppress;
    }

    pub fn set_vertical_scroll_handle(&mut self, handle: Option<ScrollHandle>) {
        self.interaction.vertical_scroll_handle = handle;
        // Offsets of another handle say nothing about this one.
        self.layout.painted_scroll_offset = None;
    }

    /// Scroll a multiline field inside its own border, up to `max_height` design px.
    /// The text always reserves scrollbar space so wrapping stays stable.
    pub fn set_scrollable(
        &mut self,
        scroll: ScrollHandle,
        max_height: f32,
        cx: &mut Context<Self>,
    ) {
        assert!(self.multiline && max_height.is_finite() && max_height > 0.0);
        self.set_vertical_scroll_handle(Some(scroll));
        self.scroll_max_height = Some(max_height);
        self.invalidate_layout_caches();
        cx.notify();
    }

    /// Enable content-width layout: a multiline input lays out at its widest-line
    /// width so an outer `overflow_scroll` container can scroll it horizontally
    /// and drive a real horizontal `max_offset` on the shared scroll handle.
    pub fn set_content_width_layout(&mut self, enabled: bool) {
        if enabled && self.content_width_cache.is_none() {
            self.rebuild_content_width_cache();
        }
        self.interaction.content_width_layout = enabled;
    }

    /// Whether the buffer is currently wrapping long lines.
    #[cfg(any(test, feature = "test-support"))]
    pub fn soft_wrap(&self) -> bool {
        self.soft_wrap
    }

    /// How many visual rows each logical line occupies under the current wrap
    /// width, or an empty slice when the counts are not yet in step with the
    /// text (before the first prepaint, or between an edit and the wrap pass).
    ///
    /// For visual coordinates use [`Self::wrap_projection`], which reuses
    /// the element's measurement across frames.
    pub fn wrap_row_counts(&self) -> &[usize] {
        if !(self.multiline && self.soft_wrap) {
            return &[];
        }
        &self.wrap.row_counts
    }

    /// Snapshot of the input's measured wrap positions. During edits the
    /// caller may already be displaying the new number of lines.
    pub fn wrap_projection(&self, line_count: usize) -> WrapProjection {
        if line_count == 0 || self.wrap_row_counts().len() != line_count {
            return WrapProjection::unwrapped(line_count);
        }
        self.wrap.projection().clone()
    }

    pub fn set_soft_wrap(&mut self, soft_wrap: bool, cx: &mut Context<Self>) {
        if soft_wrap {
            self.layout.scroll_x = px(0.0);
            if let Some(handle) = &self.interaction.vertical_scroll_handle {
                let offset = handle.offset();
                if offset.x != px(0.0) {
                    handle.set_offset(point(px(0.0), offset.y));
                }
            }
        }
        if self.soft_wrap == soft_wrap {
            return;
        }
        self.soft_wrap = soft_wrap;
        self.invalidate_layout_caches();
        if soft_wrap {
            self.request_wrap_recompute();
        }
        if !soft_wrap {
            self.wrap.last_rows = None;
        }
        cx.notify();
    }

    /// Keep this much free at the end of every wrapped row, for what the host
    /// draws there. It is still a part of the text to click in.
    pub fn set_wrap_margin(&mut self, margin: Pixels, cx: &mut Context<Self>) {
        if self.wrap.margin != margin {
            self.wrap.margin = margin;
            cx.notify();
        }
    }

    pub fn set_masked(&mut self, masked: bool, cx: &mut Context<Self>) {
        if self.masked == masked {
            return;
        }
        self.masked = masked;
        self.invalidate_layout_caches();
        if self.multiline && self.soft_wrap {
            self.request_wrap_recompute();
        }
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn tab_size(&self) -> usize {
        self.tab_size
    }

    /// Columns a tab advances to. Tabs stay tab characters in the text.
    pub fn set_tab_size(&mut self, tab_size: usize, cx: &mut Context<Self>) {
        let tab_size = tab_size.max(1);
        if self.tab_size == tab_size {
            return;
        }
        self.tab_size = tab_size;
        self.bump_shape_style_epoch();
        self.rebuild_content_width_cache_if_present();
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn hard_wrap_column(&self) -> Option<usize> {
        self.hard_wrap_column
    }

    pub fn set_hard_wrap_column(&mut self, column: Option<usize>, cx: &mut Context<Self>) {
        if self.hard_wrap_column == column {
            return;
        }
        self.hard_wrap_column = column;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn guide_column(&self) -> Option<usize> {
        self.guide_column
    }

    pub fn set_guide_column(&mut self, column: Option<usize>, cx: &mut Context<Self>) {
        if self.guide_column == column {
            return;
        }
        self.guide_column = column;
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn reveals_whitespace(&self) -> bool {
        self.reveal_whitespace
    }

    /// Mark spaces, tabs and the ends of lines.
    pub fn set_reveal_whitespace(&mut self, reveal: bool, cx: &mut Context<Self>) {
        if self.reveal_whitespace == reveal {
            return;
        }
        self.reveal_whitespace = reveal;
        self.bump_shape_style_epoch_preserving_wrap_rows();
        cx.notify();
    }

    pub fn set_line_ending(&mut self, line_ending: &'static str) {
        self.line_ending = line_ending;
    }

    /// Detect CRLF or LF from the content, using the OS default only when
    /// there are no line breaks yet.
    pub fn detect_line_ending(content: &str) -> &'static str {
        if content.contains("\r\n") {
            "\r\n"
        } else if content.contains('\n') {
            "\n"
        } else if cfg!(windows) {
            "\r\n"
        } else {
            "\n"
        }
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn is_tab_stop(read_only: bool, chrome: &TextInputChrome, tab: TextInputTab) -> bool {
    !(read_only && *chrome == TextInputChrome::None) || tab == TextInputTab::Insert
}

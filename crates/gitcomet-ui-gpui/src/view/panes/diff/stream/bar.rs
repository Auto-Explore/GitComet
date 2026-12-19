//! The parts of the pane's bars that can change as a section loads or
//! finishes searching. Scrolling and painting a section also notify the
//! stream, so the pane only subscribes to changes in these values.

use super::DiffStreamView;
use super::source::WalkedList;
use crate::view::components::QuickSearchStatus;
use gitcomet_core::text_format::SideTextFormat;
use gpui::{App, Context, EntityId, EventEmitter, SharedString};

pub(in crate::view) struct StreamBarChanged;

impl EventEmitter<StreamBarChanged> for DiffStreamView {}

#[derive(PartialEq)]
pub(super) struct StreamBarState {
    list: Option<WalkedList>,
    position: Option<(usize, usize)>,
    search: QuickSearchStatus,
    format: Option<FormatChips>,
}

#[derive(PartialEq)]
struct FormatChips {
    renderer: EntityId,
    formats: (Option<SideTextFormat>, SideTextFormat, bool),
    attributes_rev: u64,
    tab: (u8, &'static str),
    menu: Option<SharedString>,
}

impl DiffStreamView {
    fn bar_state(&self, cx: &App) -> StreamBarState {
        let format = self.viewed_text_renderer().and_then(|renderer| {
            let pane = renderer.read(cx);
            Some(FormatChips {
                renderer: renderer.entity_id(),
                formats: pane.shown_text_formats()?,
                attributes_rev: pane.input.diff()?.text_attributes_rev,
                tab: pane.effective_tab_size(),
                menu: pane.active_context_menu_invoker.clone(),
            })
        });
        StreamBarState {
            list: self.source.walked_list(),
            position: self.file_position(),
            search: self.search_status(cx),
            format,
        }
    }

    /// Record what the parent already sees in this frame. Returning the
    /// count here saves tallying matches in preceding files twice.
    pub(in crate::view) fn record_rendered_bar(&mut self, cx: &App) -> QuickSearchStatus {
        self.bar.insert(self.bar_state(cx)).search
    }

    pub(super) fn report_bar_changes(&mut self, cx: &mut Context<Self>) {
        let current = self.bar_state(cx);
        if self.bar.as_ref() != Some(&current) {
            self.bar = Some(current);
            cx.emit(StreamBarChanged);
        }
    }
}

//! One text of the merge tool: an editor, how far it is scrolled, and the
//! space it keeps between its lines.

use super::MergeView;
use super::scroll_map::PANES;
use super::syntax::PaneSyntax;
use crate::view::components::{TextInput, TextInputChrome, TextInputOptions, TextInputTab};
use crate::view::conflict_resolver::document::{MergeInput, MergeSide};
use gpui::context::AppContextEntity as _;
use gpui::{Context, Entity, ScrollHandle};

/// The texts of a merge, in the order the scrolling counts them.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Pane {
    Local,
    Result,
    Remote,
    Base,
}

impl Pane {
    pub(in crate::view::panes::diff) const ALL: [Self; PANES] =
        [Self::Local, Self::Result, Self::Remote, Self::Base];

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn of_side(side: MergeSide) -> Self {
        match side {
            MergeSide::Local => Self::Local,
            MergeSide::Remote => Self::Remote,
        }
    }

    /// The text of the merge this pane shows, or `None` for the result.
    pub(super) fn input(self) -> Option<MergeInput> {
        match self {
            Self::Local => Some(MergeInput::Local),
            Self::Result => None,
            Self::Remote => Some(MergeInput::Remote),
            Self::Base => Some(MergeInput::Base),
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Local => "merge_local",
            Self::Result => "merge_result",
            Self::Remote => "merge_remote",
            Self::Base => "merge_base",
        }
    }

    pub(super) fn horizontal_scrollbar_id(self) -> &'static str {
        match self {
            Self::Local => "merge_local_hscrollbar",
            Self::Result => "merge_result_hscrollbar",
            Self::Remote => "merge_remote_hscrollbar",
            Self::Base => "merge_base_hscrollbar",
        }
    }
}

/// What a pane keeps space for between two of its lines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PaneGap {
    /// The row that stands for an undecided conflict without text.
    EmptyConflict { change: usize },
}

impl PaneGap {
    pub(super) fn change(self) -> usize {
        match self {
            Self::EmptyConflict { change } => change,
        }
    }
}

pub(super) struct MergePane {
    pub(super) input: Entity<TextInput>,
    pub(super) scroll: ScrollHandle,
    pub(super) syntax: PaneSyntax,
    /// What the editor's row gaps are for, in their order.
    pub(super) gaps: Vec<PaneGap>,
}

impl MergePane {
    /// The row gap that stands for a change without text.
    pub(super) fn row_of(&self, change: usize) -> Option<usize> {
        self.gaps
            .binary_search_by_key(&change, |gap| gap.change())
            .ok()
    }

    pub(super) fn new(pane: Pane, cx: &mut Context<MergeView>) -> Self {
        let scroll = ScrollHandle::new();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(
                TextInputOptions {
                    multiline: true,
                    read_only: pane != Pane::Result,
                    chrome: TextInputChrome::None,
                    tab: TextInputTab::Insert,
                    ..Default::default()
                },
                cx,
            );
            // The panes have menus of their own.
            input.set_suppress_right_click(true);
            input.set_content_width_layout(true);
            input.set_vertical_scroll_handle(Some(scroll.clone()));
            input.set_editor_font(cx);
            input
        });
        Self {
            input,
            scroll,
            syntax: PaneSyntax::default(),
            gaps: Vec::new(),
        }
    }
}

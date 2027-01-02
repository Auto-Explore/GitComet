//! One text of the merge tool: an editor, how far it is scrolled, and the
//! space it keeps between its lines.

use super::MergeView;
use super::buttons::side_name;
use super::scroll_map::PANES;
use super::syntax::PaneSyntax;
use crate::kit::HighlightProvider;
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

    pub(super) fn of_input(input: MergeInput) -> Self {
        match input {
            MergeInput::Local => Self::Local,
            MergeInput::Remote => Self::Remote,
            MergeInput::Base => Self::Base,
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

    /// What people call the text of this pane.
    pub(in crate::view::panes::diff) fn name(self) -> &'static str {
        match self {
            Self::Local => side_name(MergeSide::Local),
            Self::Result => "Result",
            Self::Remote => side_name(MergeSide::Remote),
            Self::Base => "Base",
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

    pub(super) fn fold_id(self) -> &'static str {
        match self {
            Self::Local => "merge_fold_local",
            Self::Result => "merge_fold_result",
            Self::Remote => "merge_fold_remote",
            Self::Base => "merge_fold_base",
        }
    }

    pub(super) fn vertical_scrollbar_id(self) -> &'static str {
        match self {
            Self::Local => "merge_local_scrollbar",
            Self::Result => "merge_result_scrollbar",
            Self::Remote => "merge_remote_scrollbar",
            Self::Base => "merge_base_scrollbar",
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

/// What a pane keeps space for between two of its lines, in the order of the
/// changes.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct PaneGap {
    pub(super) change: usize,
    pub(super) kind: GapKind,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum GapKind {
    /// Unchanged lines above the change, or below the last one.
    Fold,
    /// The card in place of a change that needs a decision.
    Card,
    /// The row that stands for an undecided conflict without text.
    EmptyConflict,
    /// The card below a change that shows its base.
    BaseCard,
}

pub(super) struct MergePane {
    pub(super) input: Entity<TextInput>,
    pub(super) scroll: ScrollHandle,
    pub(super) syntax: PaneSyntax,
    /// What colours the text now, for excerpts of it, and the key it has.
    pub(super) colours: Option<(u64, HighlightProvider)>,
    /// What the editor's row gaps are for, in their order.
    pub(super) gaps: Vec<PaneGap>,
}

impl MergePane {
    pub(super) fn new(pane: Pane, cx: &mut Context<MergeView>) -> Self {
        let scroll = ScrollHandle::new();
        Self {
            input: editor(pane != Pane::Result, &scroll, cx),
            scroll,
            syntax: PaneSyntax::default(),
            colours: None,
            gaps: Vec::new(),
        }
    }

    /// The row gap of a change, if the editor has one of this kind there.
    pub(super) fn gap(&self, change: usize, kind: GapKind) -> Option<usize> {
        self.gaps.binary_search(&PaneGap { change, kind }).ok()
    }
}

/// An editor that shows a text as wide and as high as it is, for a place that
/// scrolls it with `scroll`.
pub(super) fn editor(
    read_only: bool,
    scroll: &ScrollHandle,
    cx: &mut Context<MergeView>,
) -> Entity<TextInput> {
    cx.new(|cx| {
        let mut input = TextInput::new(
            TextInputOptions {
                multiline: true,
                read_only,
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
    })
}

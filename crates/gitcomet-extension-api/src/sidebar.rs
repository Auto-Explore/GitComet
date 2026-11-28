//! Revisioned rows and file sets for the repository sidebar.
use crate::{HostedAction, RepositoryViewContext, RowMark, SlotSignal};
use gitcomet_ui_kit::gpui::{App, SharedString};
use std::{path::PathBuf, rc::Rc, sync::Arc, time::SystemTime};

/// A theme colour for contributed text and icons, so rows follow the theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SidebarTone {
    #[default]
    Primary,
    Secondary,
    Muted,
    Accent,
    Success,
    Warning,
    Danger,
}

/// One piece of a row line. The host lays spans out left to right.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum SidebarSpan {
    Text {
        text: SharedString,
        tone: SidebarTone,
    },
    Icon {
        path: SharedString,
        tone: SidebarTone,
    },
    Mark(RowMark),
    /// Shown as a relative time ("5 mins ago"), formatted on every paint so
    /// it never goes stale.
    Time(SystemTime),
}

impl SidebarSpan {
    pub fn text(text: impl Into<SharedString>, tone: SidebarTone) -> Self {
        Self::Text {
            text: text.into(),
            tone,
        }
    }

    pub fn icon(path: impl Into<SharedString>, tone: SidebarTone) -> Self {
        Self::Icon {
            path: path.into(),
            tone,
        }
    }

    pub fn time(at: SystemTime) -> Self {
        Self::Time(at)
    }
}

/// A second line under a row's label, made of spans.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SidebarLine {
    pub spans: Vec<SidebarSpan>,
}

impl SidebarLine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, span: SidebarSpan) -> Self {
        self.spans.push(span);
        self
    }
}

/// A one-line row: an icon, a label, trailing spans that the label
/// truncates before, and what a click and a double click do.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarLineRow {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    pub mark: Option<RowMark>,
    pub trailing: Vec<SidebarSpan>,
    pub tooltip: Option<SharedString>,
    pub action: HostedAction,
    pub secondary_action: Option<HostedAction>,
}

impl SidebarLineRow {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: HostedAction,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            mark: None,
            trailing: Vec::new(),
            tooltip: None,
            action,
            secondary_action: None,
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_mark(mut self, mark: RowMark) -> Self {
        self.mark = Some(mark);
        self
    }

    pub fn with_trailing(mut self, span: SidebarSpan) -> Self {
        self.trailing.push(span);
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// Runs on the second click of a double click; the first click of it
    /// has already run `action`, as on the built-in rows.
    pub fn with_secondary_action(mut self, action: HostedAction) -> Self {
        self.secondary_action = Some(action);
        self
    }
}

/// A contributed row: one line, or two with a detail line under it.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarRow {
    pub line: SidebarLineRow,
    pub detail: Option<SidebarLine>,
}

impl SidebarRow {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        action: HostedAction,
    ) -> Self {
        SidebarLineRow::new(id, label, action).into()
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.line = self.line.with_icon(icon);
        self
    }

    pub fn with_mark(mut self, mark: RowMark) -> Self {
        self.line = self.line.with_mark(mark);
        self
    }

    pub fn with_trailing(mut self, span: SidebarSpan) -> Self {
        self.line = self.line.with_trailing(span);
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.line = self.line.with_tooltip(tooltip);
        self
    }

    pub fn with_secondary_action(mut self, action: HostedAction) -> Self {
        self.line = self.line.with_secondary_action(action);
        self
    }

    pub fn with_detail(mut self, detail: SidebarLine) -> Self {
        self.detail = Some(detail);
        self
    }
}

impl From<SidebarLineRow> for SidebarRow {
    fn from(line: SidebarLineRow) -> Self {
        Self { line, detail: None }
    }
}

/// The sidebar's own sections, for placing contributed sections among them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BuiltinSection {
    LocalBranches,
    RemoteBranches,
    Worktrees,
    Submodules,
    Annex,
    Stashes,
    Tags,
}

/// Where a contributed section goes. A section placed by one the repository
/// does not show goes to the end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SidebarPlacement {
    Before(BuiltinSection),
    After(BuiltinSection),
    #[default]
    End,
}

pub type SidebarFileOpen = Rc<dyn Fn(&PathBuf, &mut App)>;
pub type SidebarSectionsProvider =
    Rc<dyn Fn(&RepositoryViewContext, &App) -> Vec<SidebarSectionRows>>;

#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarFileSet {
    pub paths: Arc<[PathBuf]>,
    pub open: SidebarFileOpen,
}

#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarSectionRows {
    pub id: SharedString,
    pub title: SharedString,
    pub rows: Vec<SidebarRow>,
    pub files: Option<SidebarFileSet>,
    pub placement: SidebarPlacement,
}

impl SidebarSectionRows {
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        rows: Vec<SidebarRow>,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            rows,
            files: None,
            placement: SidebarPlacement::End,
        }
    }

    pub fn with_files(mut self, files: SidebarFileSet) -> Self {
        self.files = Some(files);
        self
    }

    pub fn with_placement(mut self, placement: SidebarPlacement) -> Self {
        self.placement = placement;
        self
    }
}

/// Invoked when this provider's revision or the repository lifetime changes.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarProvider {
    pub signal: SlotSignal,
    pub sections: SidebarSectionsProvider,
}

impl SidebarProvider {
    pub fn new(
        signal: SlotSignal,
        sections: impl Fn(&RepositoryViewContext, &App) -> Vec<SidebarSectionRows> + 'static,
    ) -> Self {
        Self {
            signal,
            sections: Rc::new(sections),
        }
    }
}

impl SidebarFileSet {
    pub fn new(
        paths: impl Into<Arc<[PathBuf]>>,
        open: impl Fn(&PathBuf, &mut App) + 'static,
    ) -> Self {
        Self {
            paths: paths.into(),
            open: Rc::new(open),
        }
    }

    /// File rows use the same action contract as other sidebar contributions.
    pub fn rows(&self) -> impl Iterator<Item = SidebarRow> + '_ {
        self.paths.iter().map(|path| {
            let label: SharedString = path.to_string_lossy().into_owned().into();
            let path = path.clone();
            let open = self.open.clone();
            SidebarRow::new(
                label.clone(),
                label,
                HostedAction::new("Open file", move |cx| open(&path, cx)),
            )
            .with_icon("icons/file.svg")
        })
    }
}

//! Revisioned rows and file sets for the repository sidebar.
use crate::{HostedAction, HostedMenuItem, RepositoryViewContext, RowMark, SlotSignal};
use gitcomet_core::domain::CommitId;
use gitcomet_ui_kit::gpui::{App, SharedString};
use std::{collections::HashMap, path::PathBuf, rc::Rc, sync::Arc, time::SystemTime};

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
#[derive(Clone)]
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
    /// Shown as a short age ("5m", "2d"), formatted on every paint so it
    /// never goes stale. A contributed row's first time, in its detail or
    /// else its trailing spans, ends the row where built-in rows show theirs.
    Time(SystemTime),
    /// A small icon button; its click runs `action` instead of the row's.
    Button {
        icon: SharedString,
        tooltip: SharedString,
        action: HostedAction,
    },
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

    pub fn button(
        icon: impl Into<SharedString>,
        tooltip: impl Into<SharedString>,
        action: HostedAction,
    ) -> Self {
        Self::Button {
            icon: icon.into(),
            tooltip: tooltip.into(),
            action,
        }
    }
}

/// A row's menu, asked for when the row is right-clicked or its "⋮" clicked.
pub type SidebarRowMenu = Rc<dyn Fn(&App) -> Vec<HostedMenuItem>>;

/// A row's detail: spans shown after a "·" as a note on the row's one line.
/// Its texts and times run together into one text cut at its end, and the
/// note gives way, cut then left out, before the row's name is cut.
#[derive(Clone, Default)]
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

/// A one-line row: an icon, a label, a mark and trailing spans after it that
/// stay whole and are left out, last first, once the label is at its
/// shortest, and what a click and a double click do. With a menu, a "⋮"
/// that opens it takes the place of the row's time while the pointer is on
/// the row.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarLineRow {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: Option<SharedString>,
    /// The icon's colour, e.g. a status.
    pub icon_tone: SidebarTone,
    pub mark: Option<RowMark>,
    pub trailing: Vec<SidebarSpan>,
    pub tooltip: Option<SharedString>,
    pub action: HostedAction,
    pub secondary_action: Option<HostedAction>,
    pub menu: Option<SidebarRowMenu>,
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
            icon_tone: SidebarTone::Primary,
            mark: None,
            trailing: Vec::new(),
            tooltip: None,
            action,
            secondary_action: None,
            menu: None,
        }
    }

    pub fn with_icon_tone(mut self, tone: SidebarTone) -> Self {
        self.icon_tone = tone;
        self
    }

    pub fn with_menu(mut self, menu: impl Fn(&App) -> Vec<HostedMenuItem> + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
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

/// A contributed row, one line: its detail is a note after the label.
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

    pub fn with_icon_tone(mut self, tone: SidebarTone) -> Self {
        self.line = self.line.with_icon_tone(tone);
        self
    }

    pub fn with_menu(mut self, menu: impl Fn(&App) -> Vec<HostedMenuItem> + 'static) -> Self {
        self.line = self.line.with_menu(menu);
        self
    }
}

/// Rows a section keeps behind one collapsible line, e.g. older items.
/// The sidebar's search looks inside a collapsed group too.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarGroup {
    pub id: SharedString,
    pub label: SharedString,
    pub rows: Vec<SidebarRow>,
    pub collapsed_by_default: bool,
}

impl SidebarGroup {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        rows: Vec<SidebarRow>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            rows,
            collapsed_by_default: false,
        }
    }

    pub fn collapsed_by_default(mut self) -> Self {
        self.collapsed_by_default = true;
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
    /// Keep it stable: the user's saved choices for the section, such as
    /// folding or hiding it, are kept under it.
    pub id: SharedString,
    pub title: SharedString,
    pub rows: Vec<SidebarRow>,
    pub files: Option<SidebarFileSet>,
    pub placement: SidebarPlacement,
    /// Drawn in the header's icon column, like the built-in sections' icons,
    /// and as the section's icon in the collapsed rail. A section without
    /// one shows `icons/box.svg`.
    pub icon: Option<SharedString>,
    /// What a click on the header does instead of folding the section,
    /// which is what every header does by default; the header's chevron
    /// still folds it. Its label is the header's tooltip. While the header
    /// is stuck to an edge of the list, away from its rows, a click scrolls
    /// to them instead, as a stuck folder's does.
    pub header_action: Option<HostedAction>,
    /// After `rows`, each behind its own collapsible line.
    pub groups: Vec<SidebarGroup>,
    /// Shown, quietly, when the section has no rows or groups; without it an
    /// empty section is not drawn.
    pub empty_caption: Option<SharedString>,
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
            icon: None,
            header_action: None,
            groups: Vec::new(),
            empty_caption: None,
        }
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_header_action(mut self, action: HostedAction) -> Self {
        self.header_action = Some(action);
        self
    }

    pub fn with_group(mut self, group: SidebarGroup) -> Self {
        self.groups.push(group);
        self
    }

    pub fn with_empty_caption(mut self, caption: impl Into<SharedString>) -> Self {
        self.empty_caption = Some(caption.into());
        self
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

/// A built-in row other than a branch, by what it shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BuiltinRowKey {
    Worktree(PathBuf),
    Stash(CommitId),
    Tag(String),
    Submodule(PathBuf),
    /// A git-annex repository, by its UUID.
    Annex(String),
}

/// A branch row, by the branch it shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BranchRowKey {
    Local(String),
    Remote { remote: String, branch: String },
}

/// What an extension adds to a built-in row, on the row's one line. The
/// detail is a note right after the row's name: the row's own notes follow
/// it and give way first, then it gives way before the name is cut. The
/// trailing spans are one part after the row's own status, before its time,
/// and are left out before that status.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct SidebarRowPatch {
    pub trailing: Vec<SidebarSpan>,
    pub detail: Option<SidebarLine>,
    pub tooltip: Option<SharedString>,
}

impl SidebarRowPatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_trailing(mut self, span: SidebarSpan) -> Self {
        self.trailing.push(span);
        self
    }

    pub fn with_detail(mut self, detail: SidebarLine) -> Self {
        self.detail = Some(detail);
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    fn followed_by(mut self, then: Self) -> Self {
        self.trailing.extend(then.trailing);
        self.detail = match (self.detail, then.detail) {
            (Some(mut first), Some(second)) => {
                first.spans.extend(second.spans);
                Some(first)
            }
            (first, second) => first.or(second),
        };
        self.tooltip = joined_tooltip(self.tooltip, then.tooltip);
        self
    }
}

/// Two decorations' tooltips, one line each.
fn joined_tooltip(
    first: Option<SharedString>,
    second: Option<SharedString>,
) -> Option<SharedString> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}\n{second}").into()),
        (first, second) => first.or(second),
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub enum SidebarRowOverride {
    Hide,
    /// The row is drawn as this one, in the built-in row's place; its own
    /// click, double click and menu are gone.
    Replace(Box<SidebarRow>),
    Decorate(SidebarRowPatch),
}

/// What an extension adds to a branch row: spans after the branch's push and
/// pull marks and before its worktree badge, left out before the marks once
/// the name is at its shortest, and a tooltip.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct BranchRowPatch {
    pub trailing: Vec<SidebarSpan>,
    pub tooltip: Option<SharedString>,
}

impl BranchRowPatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_trailing(mut self, span: SidebarSpan) -> Self {
        self.trailing.push(span);
        self
    }

    pub fn with_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    fn followed_by(mut self, then: Self) -> Self {
        self.trailing.extend(then.trailing);
        self.tooltip = joined_tooltip(self.tooltip, then.tooltip);
        self
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub enum BranchRowOverride {
    Hide,
    /// One line in the branch's place: it keeps the branch's pins and sticky
    /// position, but its checkout, drag, focus eye and branch menu are gone.
    Replace(Box<SidebarLineRow>),
    Decorate(BranchRowPatch),
}

#[derive(Clone)]
#[non_exhaustive]
pub enum SectionOverride {
    Hide,
    /// These rows in the built-in section's place; their placement is
    /// ignored.
    Replace(Box<SidebarSectionRows>),
}

/// One decorator's changes to the built-in sidebar for one repository.
/// Where two decorators decorate the same row, both decorations show, in
/// registration order; any other change to a row or a section is the later
/// registration's.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct SidebarOverrides {
    pub rows: HashMap<BuiltinRowKey, SidebarRowOverride>,
    pub branches: HashMap<BranchRowKey, BranchRowOverride>,
    pub sections: HashMap<BuiltinSection, SectionOverride>,
}

impl SidebarOverrides {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_row(mut self, key: BuiltinRowKey, change: SidebarRowOverride) -> Self {
        self.rows.insert(key, change);
        self
    }

    pub fn with_branch(mut self, key: BranchRowKey, change: BranchRowOverride) -> Self {
        self.branches.insert(key, change);
        self
    }

    pub fn with_section(mut self, section: BuiltinSection, change: SectionOverride) -> Self {
        self.sections.insert(section, change);
        self
    }

    /// Adds `other`'s changes over this one's: a decoration follows this
    /// one's decoration of the same row, and any other change replaces it.
    pub fn extend(&mut self, other: SidebarOverrides) {
        for (key, change) in other.rows {
            let change = match (self.rows.remove(&key), change) {
                (Some(SidebarRowOverride::Decorate(first)), SidebarRowOverride::Decorate(then)) => {
                    SidebarRowOverride::Decorate(first.followed_by(then))
                }
                (_, change) => change,
            };
            self.rows.insert(key, change);
        }
        for (key, change) in other.branches {
            let change = match (self.branches.remove(&key), change) {
                (Some(BranchRowOverride::Decorate(first)), BranchRowOverride::Decorate(then)) => {
                    BranchRowOverride::Decorate(first.followed_by(then))
                }
                (_, change) => change,
            };
            self.branches.insert(key, change);
        }
        self.sections.extend(other.sections);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.branches.is_empty() && self.sections.is_empty()
    }
}

pub type SidebarOverridesProvider = Rc<dyn Fn(&RepositoryViewContext, &App) -> SidebarOverrides>;

/// Hides, replaces or decorates built-in rows and sections. Invoked when its
/// revision or the repository lifetime changes; the host keeps the result.
#[derive(Clone)]
#[non_exhaustive]
pub struct SidebarDecorator {
    pub signal: SlotSignal,
    pub overrides: SidebarOverridesProvider,
    pub row_menu: Option<SidebarRowMenuProvider>,
}

/// Entries for a built-in row's own menu, asked for when it is right-clicked;
/// they follow the row's entries, above a destructive last one such as a
/// worktree's Remove.
pub type SidebarRowMenuProvider =
    Rc<dyn Fn(&RepositoryViewContext, &BuiltinRowKey, &App) -> Vec<HostedMenuItem>>;

impl SidebarDecorator {
    pub fn new(
        signal: SlotSignal,
        overrides: impl Fn(&RepositoryViewContext, &App) -> SidebarOverrides + 'static,
    ) -> Self {
        Self {
            signal,
            overrides: Rc::new(overrides),
            row_menu: None,
        }
    }

    pub fn with_row_menu(
        mut self,
        menu: impl Fn(&RepositoryViewContext, &BuiltinRowKey, &App) -> Vec<HostedMenuItem> + 'static,
    ) -> Self {
        self.row_menu = Some(Rc::new(menu));
        self
    }
}

#[cfg(test)]
mod tests;

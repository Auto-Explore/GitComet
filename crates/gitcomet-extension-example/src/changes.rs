//! The example's Changes view: the working tree against HEAD in a hosted
//! file list grouped by the files' roles, the picked file in one diff pane and
//! the previous pick in a second, read-only one. Retargeting either leaves the
//! other and History as they were. The current pane decorates each file it
//! loads from the example's own records of that file. Clicking its gutter
//! flags a line; a file with flagged lines gets a flag in the list and its
//! "Flagged" chip shows only those files; clicking a flag removes it. A
//! selection can be given a note shown under it, and clicking the note
//! removes it; a flag on a noted line shows who wrote the note instead. A
//! selection can also be discussed in a view of the example's own under it,
//! with a reply box and a button closing it. A file's notes and discussions
//! go once the pane lets go of the file. While "Scroll through all files"
//! is on, the current pane stacks the list's files, each with its own
//! decoration, and the file scrolled to is the current one. A stacked file
//! with flagged lines offers to clear them in its heading, before the host's
//! own controls, and every stacked file's heading ends with a toggle that
//! marks the file viewed. The
//! current pane can pop out into a window of its own and comes back when
//! that window closes. Its action-bar context names the comparison and marks
//! the repository reviewed. When the repository has linked worktrees, the
//! list can show one of them instead (read-only).

use gitcomet_core::domain::{CommitId, DiffTarget};
use gitcomet_extension_api::{
    ChangeSource, DiffAnnotation, DiffAnnotations, DiffBar, DiffBarItem, DiffFile, DiffFileDecor,
    DiffFileNavigation, DiffHeaderButton, DiffHeaderButtonStyle, DiffHeaderItem, DiffHostedView,
    DiffInset, DiffLegendItem, DiffLineRange, DiffLineSide, DiffPane, DiffPaneEvent,
    DiffPaneOptions, DiffPanePolicy, DiffScrollAnchor, FileList, FileListFilterChip,
    FileListGroups, FileListMarks, FileListMode, FileListVisible, HostedAction, PopOutWindow,
    RepositoryViewContext, RepositoryWatch, RowGlyph, RowMark,
};
use gitcomet_ui_kit::components::{Button, TextInput, TextInputOptions};
use gitcomet_ui_kit::gpui::prelude::*;
use gitcomet_ui_kit::gpui::{
    AnyElement, App, Context, Entity, SharedString, Subscription, WeakEntity, Window, div, px,
    rgb_to_hsla,
};
use gitcomet_ui_kit::theme::AppTheme;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

mod side_panels;
use side_panels::Feature;

type Flags = BTreeSet<(DiffLineSide, u32)>;

/// The list's groups, by what a file is for; the rest show under "Other".
const ROLES: [&str; 4] = ["Code", "Tests", "Docs", "Config"];

fn role_of(path: &Path) -> Option<usize> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    if path.components().any(|part| part.as_os_str() == "tests")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
    {
        return Some(1);
    }
    match extension? {
        "md" | "txt" | "rst" => Some(2),
        "toml" | "json" | "yml" | "yaml" | "lock" => Some(3),
        "rs" | "js" | "ts" | "py" | "go" | "c" | "h" | "cpp" | "java" | "swift" => Some(0),
        _ => None,
    }
}

pub struct ChangesView {
    context: RepositoryViewContext,
    list: Result<FileList, SharedString>,
    current: Option<DiffPane>,
    previous: Option<DiffPane>,
    /// The file the current pane shows.
    current_path: Option<PathBuf>,
    /// Flagged lines by file.
    flags: BTreeMap<PathBuf, Flags>,
    /// Bumped with every flag change.
    flags_revision: u64,
    /// Files marked viewed from their headings.
    viewed: BTreeSet<PathBuf>,
    /// Each file's notes by id, while the current pane holds the file.
    notes: BTreeMap<PathBuf, Vec<(u64, DiffInset)>>,
    /// The next note's or discussion's id.
    next_id: u64,
    /// Each file's discussions, while the current pane holds the file.
    discussions: BTreeMap<PathBuf, Vec<DiffHostedView>>,
    /// The files the current pane decorates, as it asked for them.
    decorated: BTreeMap<PathBuf, DiffFile>,
    /// The window the current pane is shown in instead of here.
    popped: Option<PopOutWindow>,
    diff_panel: Option<gitcomet_extension_api::SidePanelHandle>,
    log_panel: Option<gitcomet_extension_api::SidePanelHandle>,
    /// The linked worktree the list shows, watched while it does.
    linked: Option<(PathBuf, Option<RepositoryWatch>)>,
}

/// Who the example's notes are by: there is one person using it.
const NOTE_WRITER: &str = "Example User";

/// This view's comparison: the working tree against HEAD.
fn head_comparison() -> ChangeSource {
    ChangeSource::comparison(CommitId("HEAD".into()), None, Default::default())
}

impl ChangesView {
    pub fn new(context: RepositoryViewContext, cx: &mut Context<Self>) -> Self {
        let view = cx.weak_entity();
        let list = context
            .window
            .create_file_list(
                &context.repository,
                head_comparison(),
                move |_, target, cx| {
                    let _ = view.update(cx, |this, cx| this.show(target, cx));
                },
                cx,
            )
            .map_err(|error| SharedString::from(error.to_string()));
        if let Ok(list) = &list {
            list.set_mode(FileListMode::Grouped, cx);
            let labels: Vec<SharedString> = ROLES.into_iter().map(SharedString::from).collect();
            list.set_groups(Some(FileListGroups::new(0, labels, role_of)), cx);
        }
        Self {
            context,
            list,
            current: None,
            previous: None,
            current_path: None,
            flags: BTreeMap::new(),
            flags_revision: 0,
            viewed: BTreeSet::new(),
            notes: BTreeMap::new(),
            next_id: 0,
            discussions: BTreeMap::new(),
            decorated: BTreeMap::new(),
            popped: None,
            diff_panel: None,
            log_panel: None,
            linked: None,
        }
    }

    /// The repository's linked worktrees, as the host last listed them.
    fn linked_worktrees(&self, cx: &App) -> Vec<PathBuf> {
        let Ok(state) = self.context.window.state(cx) else {
            return Vec::new();
        };
        let repository = &self.context.repository;
        state
            .repos
            .iter()
            .find(|repo| repo.id == repository.repo_id())
            .and_then(|repo| repo.worktrees.ready().cloned())
            .map(|worktrees| {
                worktrees
                    .iter()
                    .map(|worktree| worktree.path.clone())
                    .filter(|path| path != repository.workdir())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Lists `worktree`'s changes (`None`: this worktree's), clearing flags
    /// and viewed marks, which name files of the worktree they were set in.
    pub fn show_worktree(&mut self, worktree: Option<PathBuf>, cx: &mut Context<Self>) {
        let Ok(list) = &self.list else {
            return;
        };
        let source = match &worktree {
            Some(path) => ChangeSource::linked_worktree(
                path.clone(),
                gitcomet_core::domain::DiffArea::Unstaged,
                true,
            ),
            None => head_comparison(),
        };
        list.set_source(source, cx);
        self.linked = worktree.map(|path| {
            let watch = self
                .context
                .window
                .watch_worktree(&self.context.repository, &path, cx)
                .ok();
            (path, watch)
        });
        self.flags.clear();
        self.viewed.clear();
        self.flags_revision += 1;
        self.mark_flagged_files(cx);
        cx.notify();
    }

    pub fn popped(&self) -> Option<&PopOutWindow> {
        self.popped.as_ref()
    }

    /// Shows the current pane in a window of its own until that closes.
    fn pop_out(&mut self, cx: &mut Context<Self>) {
        let Some(current) = &self.current else {
            return;
        };
        if self.popped.is_some() || self.diff_is_docked(cx) {
            return;
        }
        let pane = current.view();
        let view = cx.weak_entity();
        self.popped = self
            .context
            .window
            .open_window(
                "Diff",
                move |_, _| pane,
                move |cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.popped = None;
                        cx.notify();
                    });
                },
                cx,
            )
            .ok();
        cx.notify();
    }

    /// Options for the current pane: each file's decoration and the bar.
    fn current_options(&self, cx: &mut Context<Self>) -> DiffPaneOptions {
        let view = cx.weak_entity();
        let (back, ahead) = (view.clone(), view.clone());
        let owner = cx.weak_entity();
        let decorated = cx.weak_entity();
        let headed = cx.weak_entity();
        DiffPaneOptions {
            on_event: Some(Rc::new(move |event, cx| {
                let _ = owner.update(cx, |this, cx| match event {
                    DiffPaneEvent::TargetChanged(None) => this.close_empty_side_diff(cx),
                    DiffPaneEvent::FileReleased(file) => this.forget_file(&file),
                    DiffPaneEvent::FileViewed(target) => this.view_file(&target, cx),
                    _ => {}
                });
            })),
            file_decor: Some(Rc::new(move |file, cx| {
                decorated
                    .update(cx, |this, cx| this.decor_of(file, cx))
                    .unwrap_or_default()
            })),
            // Previous and next follow the list's drawn order, from the
            // pane's file arrows and F1/F4.
            file_navigation: DiffFileNavigation {
                previous: Some(HostedAction::new("Previous file", move |cx| {
                    step(&back, -1, cx);
                })),
                next: Some(HostedAction::new("Next file", move |cx| {
                    step(&ahead, 1, cx);
                })),
            },
            stream_header: Some(Rc::new(move |target, cx| heading(&headed, target, cx))),
            bar: self.current_bar(cx),
            ..DiffPaneOptions::default()
        }
    }

    /// The pane's bar: where the file sits in the list as drawn, and a note
    /// under the selected lines.
    fn current_bar(&self, cx: &mut Context<Self>) -> DiffBar {
        let noted = cx.weak_entity();
        let discussed = cx.weak_entity();
        let bar = DiffBar::new()
            .with_item(
                DiffBarItem::new("note", "Add note", move |range, cx| {
                    if let Some(range) = range {
                        add_note(&noted, range, cx);
                    }
                })
                .with_icon("icons/pencil.svg")
                .with_tooltip("Add a note under the selected lines")
                .enabled_when(Option::is_some, "Select lines in the diff to add a note."),
            )
            .with_item(
                DiffBarItem::new("discuss", "Discuss", move |range, cx| {
                    if let Some(range) = range {
                        discuss(&discussed, range, cx);
                    }
                })
                .with_tooltip("Discuss the selected lines under them")
                .enabled_when(Option::is_some, "Select lines in the diff to discuss them."),
            );
        match self.position(cx) {
            Some((index, count)) => bar.with_position(index, count),
            None => bar,
        }
    }

    /// The current file's place in the list as drawn, and the list's length.
    fn position(&self, cx: &App) -> Option<(usize, usize)> {
        let list = self.list.as_ref().ok()?;
        let paths = list.ordered_paths(cx);
        let current = self.current_path.as_ref()?;
        let index = paths.iter().position(|path| path == current)?;
        Some((index, paths.len()))
    }

    /// The list, and the file `direction` places from the current one in
    /// its drawn order.
    fn neighbour(&self, direction: i8, cx: &App) -> Option<(FileList, PathBuf)> {
        let list = self.list.as_ref().ok()?;
        let paths = list.ordered_paths(cx);
        let at = self
            .current_path
            .as_ref()
            .and_then(|current| paths.iter().position(|path| path == current));
        let next = match (at, direction) {
            (Some(at), d) if d < 0 => at.checked_sub(1)?,
            (Some(at), _) => at + 1,
            (None, _) => 0,
        };
        Some((list.clone(), paths.get(next)?.clone()))
    }

    /// The current file's flagged lines.
    pub fn flags(&self) -> &Flags {
        self.flags_of(self.current_path.as_deref())
    }

    fn flags_of(&self, path: Option<&Path>) -> &Flags {
        static NONE: Flags = BTreeSet::new();
        path.and_then(|path| self.flags.get(path)).unwrap_or(&NONE)
    }

    /// `file`'s decoration: its flags, notes and discussions, with gutter
    /// clicks that flag its lines (a flag's own click removes it).
    fn decor_of(&mut self, file: &DiffFile, cx: &mut Context<Self>) -> DiffFileDecor {
        let DiffFile::Target(target) = file else {
            return DiffFileDecor::default();
        };
        let Some(path) = target.file_path().map(Path::to_path_buf) else {
            return DiffFileDecor::default();
        };
        self.decorated.insert(path.clone(), file.clone());
        let view = cx.weak_entity();
        let flagged = path.clone();
        let toggle: gitcomet_extension_api::DiffGutterAction = Rc::new(move |side, line, cx| {
            let _ = view.update(cx, |this, cx| this.toggle_flag(&flagged, side, line, cx));
        });
        DiffFileDecor {
            annotations: self.annotations_of(&path, cx).into(),
            insets: self.notes_of(&path),
            views: self.discussions.get(&path).cloned().unwrap_or_default(),
            on_gutter_click: Some(Rc::clone(&toggle)),
            on_annotation_click: Some(toggle),
            ..DiffFileDecor::default()
        }
    }

    /// Forgets what the pane no longer shows of `file`: its notes and
    /// discussions.
    fn forget_file(&mut self, file: &DiffFile) {
        let DiffFile::Target(target) = file else {
            return;
        };
        let Some(path) = target.file_path() else {
            return;
        };
        if self.decorated.get(path) == Some(file) {
            self.decorated.remove(path);
            self.notes.remove(path);
            self.discussions.remove(path);
        }
    }

    /// Makes the file scrolled to in the current pane's stack the current
    /// one, as a pick does without moving it to the previous pane.
    fn view_file(&mut self, target: &DiffTarget, cx: &mut Context<Self>) {
        self.current_path = target.file_path().map(Path::to_path_buf);
        if let Some(current) = &self.current {
            current.set_bar(self.current_bar(cx), cx);
        }
        self.show_legend(cx);
        cx.notify();
    }

    /// Has the current pane decorate `path` again from the records of it.
    fn refresh(&self, path: &Path, cx: &mut Context<Self>) {
        if let (Some(current), Some(file)) = (&self.current, self.decorated.get(path)) {
            current.refresh_file(file, cx);
        }
    }

    /// Files with flagged lines.
    pub fn flagged_paths(&self) -> BTreeSet<PathBuf> {
        self.flags.keys().cloned().collect()
    }

    fn toggle_flag(&mut self, path: &Path, side: DiffLineSide, line: u32, cx: &mut Context<Self>) {
        let flags = self.flags.entry(path.to_path_buf()).or_default();
        if !flags.remove(&(side, line)) {
            flags.insert((side, line));
        }
        if flags.is_empty() {
            self.flags.remove(path);
        }
        self.show_flags_of(path, cx);
    }

    fn clear_flags(&mut self, path: &Path, cx: &mut Context<Self>) {
        if self.flags.remove(path).is_some() {
            self.show_flags_of(path, cx);
        }
    }

    fn toggle_viewed(&mut self, path: &Path, cx: &mut Context<Self>) {
        if !self.viewed.remove(path) {
            self.viewed.insert(path.to_path_buf());
        }
        self.refresh(path, cx);
    }

    /// Shows `path`'s changed flags in its diff, its heading and the list.
    fn show_flags_of(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.flags_revision += 1;
        self.refresh(path, cx);
        self.show_legend(cx);
        self.mark_flagged_files(cx);
    }

    /// `path`'s flags as annotations.
    fn annotations_of(&self, path: &Path, cx: &App) -> DiffAnnotations {
        let color = rgb_to_hsla(self.context.window.theme(cx).colors.accent.solid);
        let notes = self.notes.get(path).map(Vec::as_slice).unwrap_or_default();
        self.flags_of(Some(path)).iter().fold(
            DiffAnnotations::new(),
            |annotations, (side, line)| {
                let noted = notes
                    .iter()
                    .any(|(_, note)| (note.side, note.line) == (*side, *line));
                let flag = DiffAnnotation::new(color).with_label("Flagged");
                let flag = if noted {
                    flag.with_people([NOTE_WRITER])
                } else {
                    flag.with_glyph(RowGlyph::Icon("icons/pin.svg".into()))
                };
                annotations.with(*side, *line, flag)
            },
        )
    }

    /// The current pane's legend: what a flag is, while its file has one.
    fn show_legend(&self, cx: &mut Context<Self>) {
        let Some(current) = &self.current else {
            return;
        };
        let color = rgb_to_hsla(self.context.window.theme(cx).colors.accent.solid);
        let legend = if self.flags().is_empty() {
            Vec::new()
        } else {
            vec![DiffLegendItem::new("Flagged", color)]
        };
        current.set_legend(legend, cx);
    }

    /// Flags the flagged files in the list and offers a chip showing only them.
    fn mark_flagged_files(&self, cx: &mut Context<Self>) {
        let Ok(list) = &self.list else {
            return;
        };
        let color = rgb_to_hsla(self.context.window.theme(cx).colors.accent.solid);
        let mark =
            RowMark::new(color).with_glyph(RowGlyph::Icon(crate::review::FLAG_ICON_PATH.into()));
        let rows: BTreeMap<PathBuf, RowMark> = self
            .flags
            .keys()
            .map(|path| (path.clone(), mark.clone()))
            .collect();
        list.set_marks(FileListMarks::new(self.flags_revision, rows), cx);
        let visible = FileListVisible::new(self.flags_revision, self.flagged_paths());
        list.set_filter_chips(vec![FileListFilterChip::visible("Flagged", visible)], cx);
    }

    /// The current file's notes.
    pub fn notes(&self) -> Vec<DiffInset> {
        self.current_path
            .as_deref()
            .map(|path| self.notes_of(path))
            .unwrap_or_default()
    }

    fn notes_of(&self, path: &Path) -> Vec<DiffInset> {
        self.notes
            .get(path)
            .into_iter()
            .flatten()
            .map(|(_, note)| note.clone())
            .collect()
    }

    /// The current file's discussions.
    pub fn discussions(&self) -> &[DiffHostedView] {
        self.current_path
            .as_deref()
            .and_then(|path| self.discussions.get(path))
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub fn current(&self) -> Option<&DiffPane> {
        self.current.as_ref()
    }

    pub fn previous(&self) -> Option<&DiffPane> {
        self.previous.as_ref()
    }

    fn pane(
        &self,
        target: DiffTarget,
        options: DiffPaneOptions,
        cx: &mut Context<Self>,
    ) -> Option<DiffPane> {
        self.context
            .window
            .create_diff_pane(&self.context.repository, target, options, cx)
            .ok()
    }

    /// Shows `target` in the current pane and moves what it showed to the
    /// previous one.
    fn show(&mut self, target: DiffTarget, cx: &mut Context<Self>) {
        let Some(current) = self.current.clone() else {
            self.current_path = target.file_path().map(Path::to_path_buf);
            let options = self.current_options(cx);
            self.current = self.pane(target, options, cx);
            if let (Some(current), Ok(list)) = (&self.current, &self.list) {
                current.set_file_list(Some(list), cx);
            }
            cx.notify();
            return;
        };
        let shown = current.target(cx);
        if shown.as_ref() == Some(&target) {
            return;
        }
        if let Some(shown) = shown {
            match &self.previous {
                Some(previous) => previous.set_target(shown, cx),
                None => {
                    let options = DiffPaneOptions {
                        policy: DiffPanePolicy::read_only(),
                        ..DiffPaneOptions::default()
                    };
                    self.previous = self.pane(shown, options, cx);
                }
            }
        }
        self.current_path = target.file_path().map(Path::to_path_buf);
        current.set_target(target, cx);
        self.show_legend(cx);
        let bar = self.current_bar(cx);
        current.set_bar(bar, cx);
        cx.notify();
    }
}

/// A stacked file's heading: a button that clears the file's flags, the
/// host's own controls, then a toggle that marks the file viewed.
fn heading(view: &WeakEntity<ChangesView>, target: &DiffTarget, cx: &App) -> Vec<DiffHeaderItem> {
    let host_controls = [DiffHeaderItem::ViewControls, DiffHeaderItem::StageToggle];
    let (Some(path), Some(changes)) = (target.file_path(), view.upgrade()) else {
        return host_controls.into();
    };
    let changes = changes.read(cx);
    let clear_flags = changes
        .flags
        .get(path)
        .map(|flags| clear_flags_button(view, path, flags.len()));
    let viewed = viewed_toggle(view, path, changes.viewed.contains(path));
    clear_flags
        .into_iter()
        .chain(host_controls)
        .chain([viewed])
        .collect()
}

/// Says how many flags it clears, since clearing cannot be undone.
fn clear_flags_button(view: &WeakEntity<ChangesView>, path: &Path, count: usize) -> DiffHeaderItem {
    let (view, path) = (view.clone(), path.to_path_buf());
    let clear = HostedAction::new("Clear this file's flags", move |cx| {
        let _ = view.update(cx, |this, cx| this.clear_flags(&path, cx));
    });
    let label = match count {
        1 => "Clear 1 flag".to_string(),
        count => format!("Clear {count} flags"),
    };
    DiffHeaderItem::Button(
        DiffHeaderButton::new("clear_flags", crate::review::FLAG_OFF_ICON_PATH, clear)
            .with_label(label),
    )
}

fn viewed_toggle(view: &WeakEntity<ChangesView>, path: &Path, viewed: bool) -> DiffHeaderItem {
    let (view, path) = (view.clone(), path.to_path_buf());
    let (tooltip, icon, style) = if viewed {
        (
            "Mark this file not viewed",
            "icons/circle_check.svg",
            DiffHeaderButtonStyle::Selected,
        )
    } else {
        (
            "Mark this file viewed",
            "icons/eye.svg",
            DiffHeaderButtonStyle::Plain,
        )
    };
    let toggle = HostedAction::new(tooltip, move |cx| {
        let _ = view.update(cx, |this, cx| this.toggle_viewed(&path, cx));
    });
    DiffHeaderItem::Button(
        DiffHeaderButton::new("viewed", icon, toggle)
            .with_label("Viewed")
            .with_style(style),
    )
}

/// Picks the file `direction` places from the current one, as a click on it
/// would. The list is told outside the view's update: picking a file calls
/// back into the view.
fn step(view: &WeakEntity<ChangesView>, direction: i8, cx: &mut App) {
    if let Ok(Some((list, path))) = view.read_with(cx, |this, cx| this.neighbour(direction, cx)) {
        list.select_path(&path, cx);
    }
}

/// Notes the selection under its last line.
fn add_note(view: &WeakEntity<ChangesView>, range: DiffLineRange, cx: &mut App) {
    let _ = view.update(cx, |this, cx| {
        let text = if range.start == range.end {
            format!("Note on line {}", range.start)
        } else {
            format!("Note on lines {}–{}", range.start, range.end)
        };
        let Some(path) = this.current_path.clone() else {
            return;
        };
        let id = this.next_id;
        this.next_id += 1;
        let owner = cx.weak_entity();
        let noted = path.clone();
        let remove = HostedAction::new("Remove note", move |cx| {
            let _ = owner.update(cx, |this, cx| {
                if let Some(notes) = this.notes.get_mut(&noted) {
                    notes.retain(|(note, _)| *note != id);
                }
                this.refresh(&noted, cx);
            });
        });
        let note =
            DiffInset::new(range.side, range.end, [SharedString::from(text)]).with_action(remove);
        this.notes.entry(path.clone()).or_default().push((id, note));
        this.refresh(&path, cx);
    });
}

/// Opens a discussion of the selection under its last line.
fn discuss(view: &WeakEntity<ChangesView>, range: DiffLineRange, cx: &mut App) {
    let _ = view.update(cx, |this, cx| {
        let Some(path) = this.current_path.clone() else {
            return;
        };
        let id = this.next_id;
        this.next_id += 1;
        let owner = cx.weak_entity();
        let discussed = path.clone();
        let theme = this.context.window.theme(cx);
        let title = if range.start == range.end {
            format!("Discussion of line {}", range.start)
        } else {
            format!("Discussion of lines {}–{}", range.start, range.end)
        };
        let discussion = cx.new(|cx| {
            let closed = cx.entity_id();
            Discussion {
                id,
                title: title.into(),
                reply: cx.new(|cx| {
                    TextInput::new(
                        TextInputOptions {
                            placeholder: "Write a reply".into(),
                            ..TextInputOptions::default()
                        },
                        cx,
                    )
                }),
                close: HostedAction::new("Close", move |cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if let Some(discussions) = this.discussions.get_mut(&discussed) {
                            discussions.retain(|view| view.view().entity_id() != closed);
                        }
                        this.refresh(&discussed, cx);
                    });
                }),
                theme,
            }
        });
        let anchor = DiffScrollAnchor {
            side: range.side,
            line: range.end,
        };
        this.discussions
            .entry(path.clone())
            .or_default()
            .push(DiffHostedView::block(anchor, discussion));
        this.refresh(&path, cx);
    });
}

/// A discussion under some lines: what it is of, a reply box, and a button
/// closing it.
struct Discussion {
    id: u64,
    title: SharedString,
    reply: Entity<TextInput>,
    close: HostedAction,
    theme: AppTheme,
}

impl Render for Discussion {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;
        div()
            .flex()
            .flex_col()
            .gap_1()
            .mx_3()
            .my_1()
            .p_2()
            .rounded(px(theme.radii.panel))
            .border_1()
            .border_color(theme.colors.stroke.subtle)
            .bg(theme.colors.surface.raised)
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.primary)
            .child(self.title.clone())
            .child(self.reply.clone())
            .child(div().flex().justify_end().child(
                Button::new(format!("example_{}_close", self.id), "Close").on_click(
                    theme,
                    cx,
                    |this, _, _, cx| this.close.invoke(cx),
                ),
            ))
    }
}

fn slot(pane: Option<&DiffPane>, empty: &'static str) -> AnyElement {
    let body = match pane {
        Some(pane) => div().size_full().child(pane.view()),
        None => div().p_3().child(empty),
    };
    div().flex_1().min_h_0().child(body).into_any_element()
}

fn popped_slot() -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .p_3()
        .child("Shown in its own window")
        .into_any_element()
}

impl Render for ChangesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.context.window.theme(cx);
        let list = match &self.list {
            Ok(list) => div().size_full().child(list.view()),
            Err(error) => div().p_3().child(error.clone()),
        };
        let docked = self.diff_is_docked(cx);
        let linked = self.linked_worktrees(cx);
        let shown = self.linked.as_ref().map(|(path, _)| path.clone());
        let worktrees = (!linked.is_empty()).then(|| {
            let entries = std::iter::once((
                "example_changes_worktree_main".to_string(),
                SharedString::from("This worktree"),
                None,
            ))
            .chain(linked.into_iter().enumerate().map(|(ix, path)| {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (
                    format!("example_changes_worktree_{ix}"),
                    SharedString::from(name),
                    Some(path),
                )
            }));
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .p_1()
                .children(entries.map(|(id, label, path)| {
                    let selected = shown == path;
                    Button::new(id, label).selected(selected).on_click(
                        theme,
                        cx,
                        move |this, _, _, cx| this.show_worktree(path.clone(), cx),
                    )
                }))
        });
        div()
            .id("example_changes_view")
            .debug_selector(|| "example_changes_view".to_string())
            .size_full()
            .flex()
            .text_color(theme.colors.foreground.primary)
            .child(
                div()
                    .w(px(240.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(theme.colors.stroke.subtle)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .p_1()
                            .when(self.current.is_some() && self.popped.is_none(), |row| {
                                row.child(
                                    Button::new("example_changes_diff_position", "Diff position")
                                        .on_click(theme, cx, |this, event, _, cx| {
                                            this.position_menu(Feature::Diff, event.position(), cx)
                                        }),
                                )
                            })
                            .child(
                                Button::new("example_changes_log_position", "Review log").on_click(
                                    theme,
                                    cx,
                                    |this, event, _, cx| {
                                        this.position_menu(Feature::ReviewLog, event.position(), cx)
                                    },
                                ),
                            ),
                    )
                    .children(worktrees)
                    .child(div().flex_1().min_h_0().child(list)),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .when(
                        !docked && self.current.is_some() && self.popped.is_none(),
                        |column| {
                            column.child(div().flex().flex_none().px_2().py_1().child(
                                Button::new("example_changes_pop_out", "Pop out").on_click(
                                    theme,
                                    cx,
                                    |this, _, _, cx| this.pop_out(cx),
                                ),
                            ))
                        },
                    )
                    .when(!docked, |column| {
                        column.child(match self.popped {
                            Some(_) => popped_slot(),
                            None => slot(self.current.as_ref(), "Pick a file"),
                        })
                    })
                    .child(slot(self.previous.as_ref(), "The previous pick shows here")),
            )
    }
}

/// The Changes view's action-bar context: what it compares, a button marking
/// the repository reviewed, and how often it was.
pub struct ChangesActions {
    context: RepositoryViewContext,
    reviews: Entity<crate::review::Reviews>,
    _observe: Subscription,
    _state: Option<gitcomet_extension_api::StateSubscription>,
}

impl ChangesActions {
    pub fn new(context: RepositoryViewContext, cx: &mut Context<Self>) -> Self {
        let reviews = crate::review::reviews(cx);
        let observe = cx.observe(&reviews, |_, _, cx| cx.notify());
        let view = cx.weak_entity();
        let repository = context.repository.repo_id();
        let state = context
            .window
            .observe_selected(
                move |state| {
                    state
                        .repos
                        .iter()
                        .find(|repo| repo.id == repository)
                        .and_then(|repo| repo.repository_mode)
                },
                move |_, _, cx| {
                    let _ = view.update(cx, |_, cx| cx.notify());
                },
                cx,
            )
            .ok();
        Self {
            context,
            reviews,
            _observe: observe,
            _state: state,
        }
    }
}

impl Render for ChangesActions {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.context.window.theme(cx);
        let bare = self.context.window.state(cx).ok().is_some_and(|state| {
            state
                .repos
                .iter()
                .find(|repo| repo.id == self.context.repository.repo_id())
                .is_some_and(|repo| repo.is_bare())
        });
        let count = self
            .reviews
            .read(cx)
            .count(self.context.window.id(), self.context.repository.workdir());
        div()
            .id("example_changes_actions")
            .debug_selector(|| "example_changes_actions".to_string())
            .flex()
            .items_center()
            .gap_2()
            .text_size(theme.ui_text(12.0))
            .text_color(theme.colors.foreground.secondary)
            .child(if bare {
                "No working tree in bare mode"
            } else {
                "Working tree against HEAD"
            })
            .child(
                Button::new("example_changes_mark_reviewed", "Mark reviewed").on_click(
                    theme,
                    cx,
                    |this, _, _, cx| {
                        let workdir = this.context.repository.workdir().to_path_buf();
                        crate::review::mark_reviewed(&this.context.window, &workdir, cx);
                    },
                ),
            )
            .child(format!("Reviewed {count} times"))
    }
}

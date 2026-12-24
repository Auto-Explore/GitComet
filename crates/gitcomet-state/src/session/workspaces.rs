use super::*;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(transparent)]
pub struct WorkspaceId(Uuid);

impl WorkspaceId {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    pub const fn from_u128(value: u128) -> Self {
        Self(Uuid::from_u128(value))
    }

    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl Default for WorkspaceId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceColor {
    Gray,
    Brown,
    Red,
    Orange,
    Yellow,
    Lime,
    Green,
    Teal,
    Cyan,
    Blue,
    Indigo,
    Purple,
    Magenta,
    Pink,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedWindowState {
    #[default]
    Windowed,
    Maximized,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct SavedWindowFrame {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Legacy coordinates of the Windows RemoteApp surface. WSLg X11 imports
/// these once, then stores placement in the regular Linux window frame.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct WslgWindowPosition {
    pub x: i32,
    pub y: i32,
}

/// Window edges a tiling window manager had snapped to when last captured.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct SavedWindowTiling {
    pub top: bool,
    pub left: bool,
    pub right: bool,
    pub bottom: bool,
}

// Session parsing is lenient: a bad value here resets only that value.
#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct PortableWindowPlacement {
    #[serde(deserialize_with = "lenient")]
    pub normal_frame: Option<SavedWindowFrame>,
    #[serde(deserialize_with = "lenient", skip_serializing_if = "Option::is_none")]
    pub wslg_position: Option<WslgWindowPosition>,
    #[serde(deserialize_with = "lenient")]
    pub captured_visible_frame: Option<SavedWindowFrame>,
    #[serde(deserialize_with = "lenient")]
    pub display_id: Option<String>,
    #[serde(deserialize_with = "lenient")]
    pub state: SavedWindowState,
    /// Diagnostic only: tiling and snapping belong to the window manager and
    /// cannot be requested back, so restore uses the last frame instead.
    #[serde(deserialize_with = "lenient")]
    pub tiled: Option<SavedWindowTiling>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidePanelPlacement {
    SplitLeft,
    SplitRight,
    LeftEdge,
    RightEdge,
}

impl SidePanelPlacement {
    pub const ALL: [Self; 4] = [
        Self::SplitLeft,
        Self::SplitRight,
        Self::LeftEdge,
        Self::RightEdge,
    ];

    pub const fn is_left(self) -> bool {
        matches!(self, Self::SplitLeft | Self::LeftEdge)
    }

    pub const fn is_edge(self) -> bool {
        matches!(self, Self::LeftEdge | Self::RightEdge)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct SidePanelLayout {
    #[serde(deserialize_with = "lenient")]
    pub placement: Option<SidePanelPlacement>,
    #[serde(deserialize_with = "lenient")]
    split_left: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    split_right: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    left_edge: Option<u32>,
    #[serde(deserialize_with = "lenient")]
    right_edge: Option<u32>,
}

impl SidePanelLayout {
    pub fn width(&self, placement: SidePanelPlacement) -> Option<u32> {
        match placement {
            SidePanelPlacement::SplitLeft => self.split_left,
            SidePanelPlacement::SplitRight => self.split_right,
            SidePanelPlacement::LeftEdge => self.left_edge,
            SidePanelPlacement::RightEdge => self.right_edge,
        }
    }

    pub fn set_width(&mut self, placement: SidePanelPlacement, width: u32) {
        let slot = match placement {
            SidePanelPlacement::SplitLeft => &mut self.split_left,
            SidePanelPlacement::SplitRight => &mut self.split_right,
            SidePanelPlacement::LeftEdge => &mut self.left_edge,
            SidePanelPlacement::RightEdge => &mut self.right_edge,
        };
        *slot = Some(width);
    }
}

pub type SidePanelLayouts = BTreeMap<String, SidePanelLayout>;

#[derive(Clone, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(default)]
pub struct WorkspaceLayout {
    pub sidebar_width: Option<u32>,
    pub details_width: Option<u32>,
    pub sidebar_collapsed: bool,
    pub change_tracking_height: Option<u32>,
    pub untracked_height: Option<u32>,
    /// Where an open diff sits: the UI's placement key. `None` and
    /// unknown keys mean full screen.
    #[serde(deserialize_with = "lenient")]
    pub diff_placement: Option<String>,
    /// History's height in a split, in design units.
    pub history_split_height: Option<u32>,
    #[serde(
        deserialize_with = "lenient_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub side_panels: SidePanelLayouts,
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub external_diff_window: Option<PortableWindowPlacement>,
    /// The configurable arrangement of docks, panels and sections. `None` for
    /// a window saved before layouts were configurable; it then starts from
    /// [`DockLayout::from_legacy`]. The fields above stay written for one
    /// release so a downgrade keeps its widths.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient"
    )]
    pub dock: Option<DockLayout>,
}

impl WorkspaceLayout {
    /// The dock layout this window should use, migrated and repaired.
    pub fn dock_layout(&self) -> DockLayout {
        let mut layout = self
            .dock
            .clone()
            .unwrap_or_else(|| DockLayout::from_legacy(self));
        layout.sanitize();
        layout
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct Workspace {
    pub id: WorkspaceId,
    pub custom_name: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tab_group_names: BTreeMap<PathBuf, String>,
    pub color: Option<WorkspaceColor>,
    pub repositories: Vec<PathBuf>,
    pub active_repository: Option<PathBuf>,
    pub restore_on_launch: bool,
    pub last_activation_order: u64,
    pub layout: WorkspaceLayout,
    pub placement: PortableWindowPlacement,
    /// Theme override in the global `theme_mode` key space; None follows the app.
    pub theme_mode: Option<String>,
    /// Unix seconds.
    pub created_at: Option<u64>,
    /// Unix seconds; bumped whenever the workspace's window gains focus.
    pub last_opened_at: Option<u64>,
    /// Extensions' per-workspace state, carried through every rebuild.
    #[serde(default)]
    pub extensions: super::ExtensionNamespaces,
}

pub fn unix_time_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

impl Workspace {
    pub fn new(repositories: Vec<PathBuf>) -> Self {
        let active_repository = repositories.first().cloned();
        Self {
            id: WorkspaceId::new(),
            custom_name: None,
            tab_group_names: BTreeMap::new(),
            color: None,
            repositories,
            active_repository,
            restore_on_launch: true,
            last_activation_order: 0,
            layout: WorkspaceLayout::default(),
            placement: PortableWindowPlacement::default(),
            theme_mode: None,
            created_at: Some(unix_time_now()),
            last_opened_at: None,
            extensions: super::ExtensionNamespaces::default(),
        }
    }

    /// Personalized workspaces outlive their last repository; anonymous ones
    /// are deleted with it.
    pub fn is_customized(&self) -> bool {
        self.custom_name
            .as_ref()
            .is_some_and(|name| !name.trim().is_empty())
            || self.color.is_some()
            || self
                .theme_mode
                .as_ref()
                .is_some_and(|mode| !mode.trim().is_empty())
            || !self.tab_group_names.is_empty()
    }

    pub fn display_name(&self) -> String {
        if let Some(name) = self
            .custom_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return name.to_string();
        }

        // The first tab in the strip, not the active one: following the
        // active tab would rename the workspace (and resize its title-bar
        // chip, shifting the tabs) every time the user switches repository.
        let base = self
            .repositories
            .first()
            .and_then(|path| path.file_name())
            .and_then(OsStr::to_str)
            .filter(|name| !name.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| "Workspace".to_string());
        let other_count = self.repositories.len().saturating_sub(1);
        if other_count == 0 {
            base
        } else {
            format!("{base} +{other_count}")
        }
    }
}

/// Only `id` is required; an entry that still fails to parse is dropped alone
/// (see [`lenient_workspaces`]).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct WorkspaceFile {
    pub(super) id: WorkspaceId,
    #[serde(default)]
    pub(super) custom_name: Option<String>,
    #[serde(
        default,
        deserialize_with = "lenient_map",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub(super) tab_group_names: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "lenient")]
    pub(super) color: Option<WorkspaceColor>,
    #[serde(default)]
    pub(super) repositories: Vec<String>,
    #[serde(default)]
    pub(super) active_repository: Option<String>,
    #[serde(default = "restore_on_launch_default")]
    pub(super) restore_on_launch: bool,
    #[serde(default)]
    pub(super) last_activation_order: u64,
    #[serde(default, deserialize_with = "lenient")]
    pub(super) layout: WorkspaceLayout,
    #[serde(default, deserialize_with = "lenient")]
    pub(super) placement: PortableWindowPlacement,
    #[serde(default)]
    pub(super) theme_mode: Option<String>,
    #[serde(default)]
    pub(super) created_at: Option<u64>,
    #[serde(default)]
    pub(super) last_opened_at: Option<u64>,
    #[serde(default, skip_serializing_if = "super::ExtensionNamespaces::is_absent")]
    pub(super) extensions: super::ExtensionNamespaces,
}

const fn restore_on_launch_default() -> bool {
    true
}

/// Drops workspace entries that fail to parse instead of failing the file.
pub(super) fn lenient_workspaces<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<WorkspaceFile>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let serde_json::Value::Array(entries) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    Ok(Some(
        entries
            .into_iter()
            .filter_map(|entry| serde_json::from_value(entry).ok())
            .collect(),
    ))
}

pub fn persist_workspaces(workspaces: &[Workspace]) -> io::Result<()> {
    let Some(path) = default_session_file_path() else {
        return Ok(());
    };
    persist_workspaces_to_path(workspaces, &path)
}

pub fn persist_workspaces_to_path(workspaces: &[Workspace], path: &Path) -> io::Result<()> {
    update_session_file(path, |file| {
        let stored_workspaces = workspaces_to_file(workspaces);

        // Keep the legacy projection coherent while the UI transition is in
        // progress and for diagnostics/performance tooling that still reads
        // the old single-window fields. Closed workspaces must not leak into this
        // projection or they would be restored by an older launch path.
        // An empty (customized) workspace must not blank the projection.
        let projected = stored_workspaces
            .iter()
            .filter(|workspace| workspace.restore_on_launch && !workspace.repositories.is_empty())
            .max_by_key(|workspace| workspace.last_activation_order);
        if let Some(workspace) = projected {
            file.open_repos.clone_from(&workspace.repositories);
            file.active_repo.clone_from(&workspace.active_repository);
            file.sidebar_width = workspace.layout.sidebar_width;
            file.details_width = workspace.layout.details_width;
            file.sidebar_collapsed = Some(workspace.layout.sidebar_collapsed);
            file.change_tracking_height = workspace.layout.change_tracking_height;
            file.untracked_height = workspace.layout.untracked_height;
            if let Some(frame) = workspace.placement.normal_frame {
                file.window_width = Some(frame.width);
                file.window_height = Some(frame.height);
            }
        } else {
            file.open_repos.clear();
            file.active_repo = None;
        }
        file.workspaces = Some(stored_workspaces);

        SessionUpdate::Write
    })
}

pub(super) fn parse_workspaces(workspaces: Vec<WorkspaceFile>) -> Vec<Workspace> {
    let mut parsed = Vec::with_capacity(workspaces.len());
    let mut seen_ids = FxHashSet::default();
    for workspace in workspaces {
        if !seen_ids.insert(workspace.id) {
            continue;
        }
        let repositories = parse_path_list(workspace.repositories);
        let active_repository = workspace
            .active_repository
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(path_from_storage_key)
            .filter(|path| repositories.contains(path));
        let workspace = Workspace {
            id: workspace.id,
            custom_name: workspace.custom_name.and_then(non_empty_string),
            tab_group_names: workspace
                .tab_group_names
                .into_iter()
                .filter(|(key, _)| !key.trim().is_empty())
                .filter_map(|(key, name)| {
                    Some((path_from_storage_key(&key), non_empty_string(name)?))
                })
                .collect(),
            color: workspace.color,
            repositories,
            active_repository,
            restore_on_launch: workspace.restore_on_launch,
            last_activation_order: workspace.last_activation_order,
            layout: workspace.layout,
            placement: workspace.placement,
            theme_mode: workspace.theme_mode.and_then(non_empty_string),
            created_at: workspace.created_at,
            last_opened_at: workspace.last_opened_at,
            extensions: workspace.extensions,
        };
        if !workspace.repositories.is_empty() || workspace.is_customized() {
            parsed.push(workspace);
        }
    }
    parsed
}

pub(super) fn workspaces_to_file(workspaces: &[Workspace]) -> Vec<WorkspaceFile> {
    let mut stored = Vec::with_capacity(workspaces.len());
    let mut seen_ids = FxHashSet::default();
    for workspace in workspaces {
        if !seen_ids.insert(workspace.id) {
            continue;
        }
        let repositories = parse_path_list(
            workspace
                .repositories
                .iter()
                .map(|path| path_storage_key(path))
                .collect(),
        );
        if repositories.is_empty() && !workspace.is_customized() {
            continue;
        }
        let active_repository = workspace
            .active_repository
            .as_ref()
            .filter(|active| repositories.contains(active))
            .map(|path| path_storage_key(path));
        stored.push(WorkspaceFile {
            id: workspace.id,
            custom_name: workspace.custom_name.clone().and_then(non_empty_string),
            tab_group_names: workspace
                .tab_group_names
                .iter()
                .map(|(key, name)| (path_storage_key(key), name.clone()))
                .collect(),
            color: workspace.color,
            repositories: repositories
                .iter()
                .map(|path| path_storage_key(path))
                .collect(),
            active_repository,
            restore_on_launch: workspace.restore_on_launch,
            last_activation_order: workspace.last_activation_order,
            layout: workspace.layout.clone(),
            placement: workspace.placement.clone(),
            theme_mode: workspace.theme_mode.clone().and_then(non_empty_string),
            created_at: workspace.created_at,
            last_opened_at: workspace.last_opened_at,
            extensions: workspace.extensions.clone(),
        });
    }
    stored
}

/// The one workspace a file without a `workspaces` array implies. Derived on
/// read only: that array appears once the UI saves workspaces, and from then
/// on store snapshots (other windows, a mergetool process) cannot rewrite it.
pub(super) fn legacy_workspace_from_projection(file: &UiSessionFile) -> Option<WorkspaceFile> {
    if file.open_repos.iter().all(|path| path.trim().is_empty()) {
        return None;
    }
    Some(WorkspaceFile {
        id: LEGACY_WORKSPACE_ID,
        custom_name: None,
        tab_group_names: BTreeMap::new(),
        color: None,
        repositories: file.open_repos.clone(),
        active_repository: file.active_repo.clone(),
        restore_on_launch: true,
        last_activation_order: 1,
        layout: WorkspaceLayout {
            sidebar_width: file.sidebar_width,
            details_width: file.details_width,
            sidebar_collapsed: file.sidebar_collapsed.unwrap_or(false),
            change_tracking_height: file.change_tracking_height,
            untracked_height: file.untracked_height,
            diff_placement: None,
            history_split_height: None,
            side_panels: SidePanelLayouts::default(),
            external_diff_window: None,
            dock: None,
        },
        placement: PortableWindowPlacement::default(),
        theme_mode: None,
        created_at: None,
        last_opened_at: None,
        extensions: super::ExtensionNamespaces::default(),
    })
}

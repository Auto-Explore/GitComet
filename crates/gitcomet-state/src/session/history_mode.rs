use super::*;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum HistoryScopeSetting {
    CurrentBranch,
    AllBranches,
}

impl From<LogScope> for HistoryScopeSetting {
    fn from(value: LogScope) -> Self {
        match value {
            HistoryMode::AllBranches => Self::AllBranches,
            HistoryMode::FullReachable
            | HistoryMode::FirstParent
            | HistoryMode::NoMerges
            | HistoryMode::MergesOnly => Self::CurrentBranch,
        }
    }
}

impl From<HistoryScopeSetting> for LogScope {
    fn from(value: HistoryScopeSetting) -> Self {
        match value {
            HistoryScopeSetting::CurrentBranch => Self::CurrentBranch,
            HistoryScopeSetting::AllBranches => Self::AllBranches,
        }
    }
}

/// The stored form of [`HistoryFocus`]. Spelled out here rather than derived on
/// the domain type so the on-disk shape stays independent of the `Arc<str>`
/// fields the walk uses.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum HistoryFocusSetting {
    LocalBranch { name: String },
    RemoteBranch { remote: String, branch: String },
    Remote { name: String },
    Tag { name: String },
}

/// Reads the stored focus map, tolerating anything it does not recognise.
///
/// This field is a preference, but it shares a file with the list of open
/// repositories: one value serde cannot parse makes the whole session file
/// unreadable, and the user silently loses every open repository and every
/// other setting with it. So an entry that will not parse is dropped and the
/// rest of the file is kept. A single object rather than a list is accepted for
/// the same reason — an earlier build stored focus as one ref.
pub(super) fn deserialize_repo_history_focus<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<BTreeMap<String, Vec<HistoryFocusSetting>>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let serde_json::Value::Object(raw) = serde_json::Value::deserialize(deserializer)? else {
        return Ok(None);
    };
    let restored = raw
        .into_iter()
        .filter_map(|(key, value)| {
            let targets = serde_json::from_value::<Vec<HistoryFocusSetting>>(value.clone())
                .or_else(|_| {
                    serde_json::from_value::<HistoryFocusSetting>(value).map(|one| vec![one])
                })
                .ok()?;
            (!targets.is_empty()).then_some((key, targets))
        })
        .collect();
    Ok(Some(restored))
}

impl From<&HistoryFocus> for HistoryFocusSetting {
    fn from(value: &HistoryFocus) -> Self {
        match value {
            HistoryFocus::LocalBranch { name } => Self::LocalBranch {
                name: name.to_string(),
            },
            HistoryFocus::RemoteBranch { remote, branch } => Self::RemoteBranch {
                remote: remote.to_string(),
                branch: branch.to_string(),
            },
            HistoryFocus::Remote { name } => Self::Remote {
                name: name.to_string(),
            },
            HistoryFocus::Tag { name } => Self::Tag {
                name: name.to_string(),
            },
        }
    }
}

impl From<HistoryFocusSetting> for HistoryFocus {
    fn from(value: HistoryFocusSetting) -> Self {
        match value {
            HistoryFocusSetting::LocalBranch { name } => Self::local_branch(name),
            HistoryFocusSetting::RemoteBranch { remote, branch } => {
                Self::remote_branch(remote, branch)
            }
            HistoryFocusSetting::Remote { name } => Self::remote(name),
            HistoryFocusSetting::Tag { name } => Self::tag(name),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum HistoryModeSetting {
    FullReachable,
    FirstParent,
    NoMerges,
    MergesOnly,
    AllBranches,
}

impl From<HistoryMode> for HistoryModeSetting {
    fn from(value: HistoryMode) -> Self {
        match value {
            HistoryMode::FullReachable => Self::FullReachable,
            HistoryMode::FirstParent => Self::FirstParent,
            HistoryMode::NoMerges => Self::NoMerges,
            HistoryMode::MergesOnly => Self::MergesOnly,
            HistoryMode::AllBranches => Self::AllBranches,
        }
    }
}

impl From<HistoryModeSetting> for HistoryMode {
    fn from(value: HistoryModeSetting) -> Self {
        match value {
            HistoryModeSetting::FullReachable => Self::FullReachable,
            HistoryModeSetting::FirstParent => Self::FirstParent,
            HistoryModeSetting::NoMerges => Self::NoMerges,
            HistoryModeSetting::MergesOnly => Self::MergesOnly,
            HistoryModeSetting::AllBranches => Self::AllBranches,
        }
    }
}

pub fn load_default_history_mode_from_path(session_file_path: &Path) -> Option<HistoryMode> {
    let file = load_file(session_file_path)?;
    file.default_history_mode.map(Into::into)
}

pub fn load_repo_history_mode_from_path(
    workdir: &Path,
    session_file_path: &Path,
) -> Option<HistoryMode> {
    let workdir_key = path_storage_key(workdir);
    let file = load_file(session_file_path)?;
    let modes = file.repo_history_modes?;
    modes.get(&workdir_key).copied().map(Into::into)
}

pub fn load_repo_history_modes_from_path(
    session_file_path: &Path,
) -> BTreeMap<String, HistoryMode> {
    let Some(file) = load_file(session_file_path) else {
        return BTreeMap::new();
    };
    file.repo_history_modes
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, v.into()))
        .collect()
}

fn repo_history_mode_setting_from_file(
    file: &UiSessionFile,
    workdir: &Path,
) -> Option<HistoryModeSetting> {
    file.repo_history_modes.as_ref().and_then(|modes| {
        workdir
            .to_str()
            .and_then(|path| modes.get(path).copied())
            .or_else(|| {
                let workdir_key = path_storage_key(workdir);
                modes.get(&workdir_key).copied()
            })
    })
}

pub fn persist_repo_history_mode_to_path(
    workdir: &Path,
    mode: HistoryMode,
    session_file_path: &Path,
) -> io::Result<()> {
    update_session_file(session_file_path, |file| {
        let mode = HistoryModeSetting::from(mode);

        if repo_history_mode_setting_from_file(file, workdir)
            .is_some_and(|existing| existing == mode)
        {
            return SessionUpdate::Unchanged;
        }

        let workdir_key = path_storage_key(workdir);
        file.repo_history_modes
            .get_or_insert_with(BTreeMap::new)
            .insert(workdir_key, mode);

        SessionUpdate::Write
    })
}

pub(crate) fn persist_repo_history_modes_batch_to_path(
    updates: &[(PathBuf, HistoryMode)],
    session_file_path: &Path,
) -> io::Result<()> {
    if updates.is_empty() {
        return Ok(());
    }

    update_session_file(session_file_path, |file| {
        let mut changed = false;

        for (workdir, mode) in updates {
            let mode = HistoryModeSetting::from(*mode);
            if repo_history_mode_setting_from_file(file, workdir)
                .is_some_and(|existing| existing == mode)
            {
                continue;
            }

            let workdir_key = path_storage_key(workdir);
            file.repo_history_modes
                .get_or_insert_with(BTreeMap::new)
                .insert(workdir_key, mode);
            changed = true;
        }

        if !changed {
            return SessionUpdate::Unchanged;
        }

        SessionUpdate::Write
    })
}

pub fn load_repo_history_scope(workdir: &Path) -> Option<LogScope> {
    let session_file_path = default_session_file_path()?;
    load_repo_history_scope_from_path(workdir, &session_file_path)
}

pub fn load_repo_history_scope_from_path(
    workdir: &Path,
    session_file_path: &Path,
) -> Option<LogScope> {
    let workdir_key = path_storage_key(workdir);
    let file = load_file(session_file_path)?;
    let scopes = file.repo_history_scopes?;
    scopes.get(&workdir_key).copied().map(Into::into)
}

pub fn load_repo_history_scopes() -> BTreeMap<String, LogScope> {
    let Some(session_file_path) = default_session_file_path() else {
        return BTreeMap::new();
    };
    load_repo_history_scopes_from_path(&session_file_path)
}

pub fn load_repo_history_scopes_from_path(session_file_path: &Path) -> BTreeMap<String, LogScope> {
    let Some(file) = load_file(session_file_path) else {
        return BTreeMap::new();
    };
    file.repo_history_scopes
        .unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, v.into()))
        .collect()
}

pub fn persist_repo_history_scope(workdir: &Path, scope: LogScope) -> io::Result<()> {
    let Some(session_file_path) = default_session_file_path() else {
        return Ok(());
    };
    persist_repo_history_scope_to_path(workdir, scope, &session_file_path)
}

pub fn persist_repo_history_scope_to_path(
    workdir: &Path,
    scope: LogScope,
    session_file_path: &Path,
) -> io::Result<()> {
    update_session_file(session_file_path, |file| {
        let scope = HistoryScopeSetting::from(scope);

        if let Some(existing_scope) = file.repo_history_scopes.as_ref().and_then(|scopes| {
            workdir
                .to_str()
                .and_then(|path| scopes.get(path).copied())
                .or_else(|| {
                    let workdir_key = path_storage_key(workdir);
                    scopes.get(&workdir_key).copied()
                })
        }) && existing_scope == scope
        {
            return SessionUpdate::Unchanged;
        }

        let workdir_key = path_storage_key(workdir);
        file.repo_history_scopes
            .get_or_insert_with(BTreeMap::new)
            .insert(workdir_key, scope);

        SessionUpdate::Write
    })
}

/// Persists the focused refs for `workdir`. An empty set clears the stored focus
/// rather than writing an empty list, so a repository that is not focused leaves
/// no entry behind.
pub fn persist_repo_history_focus_to_path(
    workdir: &Path,
    focus: &HistoryFocusSet,
    session_file_path: &Path,
) -> io::Result<()> {
    with_session_file_persist_lock(|| {
        let mut file = load_file(session_file_path).unwrap_or_default();
        let stored = file.repo_history_focus.get_or_insert_with(BTreeMap::new);
        let workdir_key = path_storage_key(workdir);
        let setting: Vec<HistoryFocusSetting> =
            focus.iter().map(HistoryFocusSetting::from).collect();
        if setting.is_empty() {
            if stored.remove(&workdir_key).is_none() {
                return Ok(());
            }
        } else {
            if stored.get(&workdir_key) == Some(&setting) {
                return Ok(());
            }
            stored.insert(workdir_key, setting);
        }
        file.version = CURRENT_SESSION_FILE_VERSION;
        persist_to_path(session_file_path, &file)
    })
}

/// The stored author filters as one value per repository. An email wins over a
/// name, since saving either removes the other.
pub(super) fn author_filters(
    names: Option<BTreeMap<String, Option<String>>>,
    emails: Option<BTreeMap<String, String>>,
) -> BTreeMap<String, HistoryAuthorFilter> {
    let names = names
        .into_iter()
        .flatten()
        .filter_map(|(workdir, name)| name.map(|name| (workdir, HistoryAuthorFilter::Name(name))));
    let emails = emails
        .into_iter()
        .flatten()
        .map(|(workdir, email)| (workdir, HistoryAuthorFilter::Email(email)));
    names.chain(emails).collect()
}

/// Persists the history author filter for `workdir`. `None` clears it.
pub fn persist_repo_history_author_filter_to_path(
    workdir: &Path,
    author: Option<&HistoryAuthorFilter>,
    session_file_path: &Path,
) -> io::Result<()> {
    update_session_file(session_file_path, |file| {
        let names = file
            .repo_history_author_filters
            .get_or_insert_with(BTreeMap::new);
        let emails = file
            .repo_history_author_emails
            .get_or_insert_with(BTreeMap::new);
        let workdir_key = path_storage_key(workdir);
        let stored = (
            names.remove(&workdir_key).flatten(),
            emails.remove(&workdir_key),
        );
        let next = match author {
            Some(HistoryAuthorFilter::Name(name)) => (Some(name.clone()), None),
            Some(HistoryAuthorFilter::Email(email)) => (None, Some(email.clone())),
            None => (None, None),
        };
        if stored == next {
            return SessionUpdate::Unchanged;
        }
        match next {
            (Some(name), _) => {
                names.insert(workdir_key, Some(name));
            }
            (_, Some(email)) => {
                emails.insert(workdir_key, email);
            }
            (None, None) => {}
        }
        SessionUpdate::Write
    })
}

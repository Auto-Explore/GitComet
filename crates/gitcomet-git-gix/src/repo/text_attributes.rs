use super::GixRepo;
use gitcomet_core::conflict_session::MarkerSize;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::services::{CancellationToken, Result};
use gitcomet_core::text_format::{
    AutoCrlf, EncodingAttr, EolPolicy, LineEnding, TabWidth, TabWidthSource, TextAttr,
    TextAttributes, TextConversion, parse_whitespace_tab_width,
};
use gix::attrs::StateRef;
use rustc_hash::FxHasher;
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

/// Attributes consulted, in the order `iter_selected` returns them.
const TEXT_ATTRIBUTES: [&str; 11] = [
    "text",
    "crlf",
    "eol",
    "diff",
    "filter",
    "working-tree-encoding",
    "encoding",
    "whitespace",
    "ident",
    "merge",
    "conflict-marker-size",
];

#[derive(Default)]
pub(super) struct AttributeIndex(Mutex<Option<AttributeSnapshot>>);

struct AttributeSnapshot {
    index: Weak<gix_fs::FileSnapshot<gix::index::File>>,
    entries: Arc<gix::index::State>,
}

impl AttributeIndex {
    pub(super) fn entries(
        &self,
        index: &gix::worktree::Index,
        cancellation: Option<&CancellationToken>,
    ) -> Result<Arc<gix::index::State>> {
        let key = Arc::downgrade(index);
        let cached = || self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snapshot) = cached().as_ref().filter(|s| s.index.ptr_eq(&key)) {
            return Ok(Arc::clone(&snapshot.entries));
        }
        let mut entries = gix::index::State::new(index.object_hash());
        for batch in index.entries().chunks(4096) {
            if let Some(token) = cancellation {
                token.check_cancelled()?;
            }
            for entry in batch {
                let path = entry.path(index);
                let Some(start) = path.len().checked_sub(b".gitattributes".len()) else {
                    continue;
                };
                if (start == 0 || path[start - 1] == b'/')
                    && path[start..].eq_ignore_ascii_case(b".gitattributes")
                {
                    entries.dangerously_push_entry(
                        entry.stat,
                        entry.id,
                        entry.flags,
                        entry.mode,
                        path,
                    );
                }
            }
        }
        let entries = Arc::new(entries);
        *cached() = Some(AttributeSnapshot {
            index: key,
            entries: Arc::clone(&entries),
        });
        Ok(entries)
    }

    pub(super) fn stack<'repo>(
        &self,
        repo: &'repo gix::Repository,
        index: &gix::worktree::Index,
    ) -> Result<gix::AttributeStack<'repo>> {
        let entries = self.entries(index, None)?;
        repo.attributes_only(
            &entries,
            gix::worktree::stack::state::attributes::Source::WorktreeThenIdMapping,
        )
        .map_err(|error| Error::new(ErrorKind::Backend(format!("read file attributes: {error}"))))
    }
}

impl GixRepo {
    pub(super) fn text_attributes_impl(&self, path: &Path) -> Result<TextAttributes> {
        let repo_path = super::diff::to_repo_path(path, &self.spec.workdir)?;
        // Configuration snapshots belong to the opened handle. Attribute
        // refreshes must also observe config changes made while it was open.
        Ok(self.resolve_text_attributes(&self.repo_with_current_config()?, &repo_path))
    }

    /// `.gitattributes` and config for `path` (repo-relative). Unreadable
    /// attribute files or config degrade to defaults, as git does for invalid
    /// values, rather than failing the load that asked.
    pub(super) fn resolve_text_attributes(
        &self,
        repo: &gix::Repository,
        path: &Path,
    ) -> TextAttributes {
        let index = repo.index_or_empty().ok();
        let matches = index.as_ref().and_then(|index| {
            let mut stack = self.attribute_index.stack(repo, index).ok()?;
            selected_attribute_values(&mut stack, path)
        });
        let mut attributes = text_attributes_from(repo, matches);
        if index.is_some_and(|index| is_unmerged(&index, path)) {
            let before = text_attributes_from(repo, values_before_merge(repo, path));
            attributes.marker_size = attributes.marker_size.after(before.marker_size);
            attributes.has_own_merge |= before.has_own_merge;
        }
        attributes
    }
}

/// How the index calls the file at `path`.
fn index_path(path: &Path) -> Option<Cow<'_, gix::bstr::BStr>> {
    let path = gix::path::into_bstr(path).ok()?;
    Some(gix::path::to_unix_separators_on_windows(path))
}

fn is_unmerged(index: &gix::index::State, path: &Path) -> bool {
    let entries = index_path(path).and_then(|path| index.entry_range(&path));
    let is_unmerged = |entry: &gix::index::Entry| entry.stage_raw() != 0;
    entries.is_some_and(|range| index.entries()[range].iter().any(is_unmerged))
}

/// The attributes that Git merged the unmerged file at `path` by. It reads them
/// before it puts the merged files in place, `.gitattributes` among them, so
/// they are those of the commit that is checked out.
fn values_before_merge(
    repo: &gix::Repository,
    path: &Path,
) -> Option<[AttrValue; TEXT_ATTRIBUTES.len()]> {
    let tree = repo.head_tree().ok()?;
    let mut entries = gix::index::State::new(repo.object_hash());
    for folder in path.ancestors().skip(1) {
        let file = folder.join(".gitattributes");
        let entry = tree.lookup_entry_by_path(&file).ok()?;
        if let Some(entry) = entry.filter(|entry| entry.mode().is_blob()) {
            entries.dangerously_push_entry(
                Default::default(),
                entry.object_id(),
                gix::index::entry::Flags::empty(),
                gix::index::entry::Mode::FILE,
                &index_path(&file)?,
            );
        }
    }
    entries.sort_entries();
    let source = gix::worktree::stack::state::attributes::Source::IdMapping;
    let mut stack = repo.attributes_only(&entries, source).ok()?;
    selected_attribute_values(&mut stack, path)
}

/// [`GixRepo::resolve_text_attributes`] on an attribute stack the caller keeps
/// across paths, so each path costs a lookup instead of a new stack.
pub(super) fn resolve_text_attributes_on(
    repo: &gix::Repository,
    stack: &mut gix::AttributeStack<'_>,
    path: &Path,
) -> TextAttributes {
    text_attributes_from(repo, selected_attribute_values(stack, path))
}

fn text_attributes_from(
    repo: &gix::Repository,
    matches: Option<[AttrValue; TEXT_ATTRIBUTES.len()]>,
) -> TextAttributes {
    let config = repo.config_snapshot();
    let config_string = |key: &str| config.string(key).map(|value| value.to_string());
    let auto_crlf = parse_auto_crlf(config_string("core.autocrlf").as_deref());
    let core_eol = match config_string("core.eol").as_deref().map(str::trim) {
        Some(value) if value.eq_ignore_ascii_case("crlf") => Some(LineEnding::CrLf),
        Some(value) if value.eq_ignore_ascii_case("lf") => Some(LineEnding::Lf),
        _ => None,
    };

    let mut attributes = TextAttributes {
        gui_encoding: config_string("gui.encoding")
            .filter(|label| !label.trim().is_empty())
            .map(|label| EncodingAttr::from_label(&label)),
        tab_width: config_string("core.whitespace")
            .as_deref()
            .and_then(parse_whitespace_tab_width)
            .map(|columns| TabWidth {
                columns,
                source: TabWidthSource::CoreWhitespace,
            }),
        ..TextAttributes::default()
    };

    let mut eol_attr = None;
    if let Some(matches) = matches {
        let [
            text,
            crlf,
            eol,
            diff,
            filter,
            wte,
            encoding,
            whitespace,
            ident,
            merge,
            marker_size,
        ] = matches;
        attributes.text = match text_attr(&text) {
            TextAttr::Unspecified => text_attr(&crlf),
            other => other,
        };
        eol_attr = match &eol {
            AttrValue::Value(value) if value.eq_ignore_ascii_case("lf") => Some(LineEnding::Lf),
            AttrValue::Value(value) if value.eq_ignore_ascii_case("crlf") => Some(LineEnding::CrLf),
            _ => None,
        };
        attributes.diff_unset = matches!(diff, AttrValue::Unset);
        // Git LFS and git-annex paths already show their payload.
        if let AttrValue::Value(filter) = &filter
            && ![
                super::large_files::LFS_FILTER_DRIVER,
                super::large_files::ANNEX_FILTER_DRIVER,
            ]
            .contains(&filter.as_str())
            && let AttrValue::Value(driver) = diff
            && let Some(command) = config
                .string_by("diff", driver.as_str(), "textconv")
                .filter(|command| !command.is_empty())
        {
            let command = command.to_string();
            let mut fingerprint = FxHasher::default();
            (filter, &driver, &command).hash(&mut fingerprint);
            for key in ["smudge", "process"] {
                config
                    .string_by("filter", filter.as_str(), key)
                    .hash(&mut fingerprint);
            }
            attributes.textconv = Some(TextConversion {
                driver,
                command,
                fingerprint: fingerprint.finish(),
            });
        }
        attributes.has_filter = matches!(filter, AttrValue::Value(_) | AttrValue::Set);
        attributes.ident = matches!(ident, AttrValue::Set);
        attributes.has_own_merge = has_own_merge(&merge, &config);
        if let AttrValue::Value(size) = marker_size {
            attributes.marker_size = MarkerSize::from_attribute(&size);
        }
        if let AttrValue::Value(label) = wte {
            attributes.working_tree_encoding = Some(EncodingAttr::from_label(&label));
        }
        if let AttrValue::Value(label) = encoding {
            attributes.encoding = Some(EncodingAttr::from_label(&label));
        }
        if let AttrValue::Value(value) = whitespace
            && let Some(columns) = parse_whitespace_tab_width(&value)
        {
            attributes.tab_width = Some(TabWidth {
                columns,
                source: TabWidthSource::Attribute,
            });
        }
    }
    attributes.eol = eol_attr;
    attributes.eol_policy = EolPolicy::resolve(attributes.text, eol_attr, auto_crlf, core_eol);
    attributes
}

enum AttrValue {
    Unspecified,
    Set,
    Unset,
    Value(String),
}

/// Whether a file's git form comes from our decoder, then EOL and ident
/// normalization, instead of gix's pipeline: gix only knows WHATWG labels
/// (and reads `latin-1` as cp1252), git uses iconv's.
pub(super) fn decodes_working_tree_encoding(attributes: &TextAttributes) -> bool {
    attributes.working_tree_encoding().is_some() && !attributes.has_filter
}

fn selected_attribute_values(
    stack: &mut gix::AttributeStack<'_>,
    path: &Path,
) -> Option<[AttrValue; TEXT_ATTRIBUTES.len()]> {
    let mut outcome = stack.selected_attribute_matches(TEXT_ATTRIBUTES);
    stack
        .at_path(path, None)
        .ok()?
        .matching_attributes(&mut outcome);
    let mut values = outcome
        .iter_selected()
        .map(|matched| match matched.assignment.state {
            StateRef::Unspecified => AttrValue::Unspecified,
            StateRef::Set => AttrValue::Set,
            StateRef::Unset => AttrValue::Unset,
            StateRef::Value(value) => AttrValue::Value(value.as_bstr().to_string()),
        });
    Some(std::array::from_fn(|_| {
        values.next().unwrap_or(AttrValue::Unspecified)
    }))
}

/// Whether Git merges a file with this `merge` attribute in another way than by
/// its lines. A name that no driver has says nothing to Git.
fn has_own_merge(merge: &AttrValue, config: &gix::config::Snapshot<'_>) -> bool {
    let default = config.string("merge.default").map(|name| name.to_string());
    let name = match merge {
        AttrValue::Set => return false,
        AttrValue::Unset => return true,
        AttrValue::Value(name) => Some(name),
        AttrValue::Unspecified => default.as_ref(),
    };
    name.is_some_and(|name| {
        let driver = config.string_by("merge", name.as_str(), "driver");
        name == "binary" || driver.is_some()
    })
}

/// Git's `git_path_check_crlf`.
fn text_attr(value: &AttrValue) -> TextAttr {
    match value {
        AttrValue::Set => TextAttr::Set,
        AttrValue::Unset => TextAttr::Unset,
        AttrValue::Value(value) if value == "auto" => TextAttr::Auto,
        AttrValue::Value(value) if value == "input" => TextAttr::Input,
        AttrValue::Value(_) | AttrValue::Unspecified => TextAttr::Unspecified,
    }
}

fn parse_auto_crlf(value: Option<&str>) -> AutoCrlf {
    let Some(value) = value.map(str::trim) else {
        return AutoCrlf::False;
    };
    if value.eq_ignore_ascii_case("input") {
        AutoCrlf::Input
    } else if value.is_empty()
        || ["true", "yes", "on", "1"]
            .iter()
            .any(|truthy| value.eq_ignore_ascii_case(truthy))
    {
        AutoCrlf::True
    } else {
        AutoCrlf::False
    }
}

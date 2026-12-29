//! Adding lines to `.gitignore` and `.gitattributes` in the repository's root.
//!
//! The read and the write happen in one worker closure. Reading in the
//! interface would hold the contents across a dialog and then write them back
//! over whatever another editor or window did meanwhile.
use super::resolve_worktree_save_target;
use gitcomet_core::error::{Error, ErrorKind};
use gitcomet_core::filesystem::{DiskVersion, Filesystem};
use gitcomet_core::repository_templates::{Template, TemplateFile, append};
use gitcomet_core::services::CommandOutput;
use gitcomet_core::{gitattributes, gitignore};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A file as it was read, which is saved only if nothing else changed it since.
struct RootFile {
    name: &'static str,
    path: PathBuf,
    version: Option<DiskVersion>,
    contents: Vec<u8>,
}

impl RootFile {
    fn read(workdir: &Path, name: &'static str) -> Result<Self, Error> {
        let (_, path) = resolve_worktree_save_target(workdir, Path::new(name))?;
        let missing = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
        let failed = |error| failed(name, "read", error, &path);
        let version = match DiskVersion::read(&path) {
            Ok(version) => Some(version),
            Err(error) if missing(&error) => None,
            Err(error) => return Err(failed(error)),
        };
        let contents = match std::fs::read(&path) {
            Ok(contents) => contents,
            Err(error) if missing(&error) => Vec::new(),
            Err(error) => return Err(failed(error)),
        };
        Ok(Self {
            name,
            path,
            version,
            contents,
        })
    }

    fn save(&self, filesystem: &mut Filesystem, contents: &[u8]) -> Result<(), Error> {
        filesystem
            .save(&self.path, contents, self.version.as_ref(), false)
            .map(drop)
            .map_err(|error| failed(self.name, "saved", error, &self.path))
    }

    fn refused(&self, reason: &str) -> Error {
        let path = self.path.display();
        let message = format!("{} {reason}; edit it manually\n{path}", self.name);
        Error::new(ErrorKind::Backend(message))
    }
}

/// The path comes last: a notification shows only the start of the text.
fn failed(name: &str, done: &str, error: std::io::Error, path: &Path) -> Error {
    let path = path.display().to_string();
    let mut message = format!("{name} could not be {done}: {error}");
    if !message.contains(&path) {
        message.push('\n');
        message.push_str(&path);
    }
    Error::new(ErrorKind::Backend(message)).with_source(error)
}

fn updated(name: &str, stdout: String) -> CommandOutput {
    CommandOutput {
        command: format!("Update {name}"),
        stdout,
        stderr: String::new(),
        exit_code: Some(0),
    }
}

pub(super) fn append_gitattributes_rule_in_workdir(
    engine: &Mutex<Filesystem>,
    workdir: &Path,
    rule: &str,
) -> Result<CommandOutput, Error> {
    let mut filesystem = engine.lock().unwrap_or_else(|e| e.into_inner());
    // Byte for byte: the file may be in any encoding.
    let file = RootFile::read(workdir, gitattributes::GITATTRIBUTES_FILE_NAME)?;
    let stdout = match gitattributes::append_rule(&file.contents, rule) {
        Some(contents) => {
            file.save(&mut filesystem, &contents)?;
            String::new()
        }
        None => gitattributes::NOTHING_TO_ADD.to_string(),
    };
    Ok(updated(file.name, stdout))
}

pub(super) fn append_gitignore_patterns_in_workdir(
    engine: &Mutex<Filesystem>,
    workdir: &Path,
    patterns: &[String],
) -> Result<CommandOutput, Error> {
    let mut filesystem = engine.lock().unwrap_or_else(|e| e.into_inner());
    let file = RootFile::read(workdir, gitignore::FILE_NAME)?;
    // Patterns already there are looked for as text, and a file in another
    // encoding must never be rewritten lossily.
    let existing = std::str::from_utf8(&file.contents)
        .map_err(|error| file.refused("is not valid UTF-8").with_source(error))?;
    let stdout = match gitignore::append_patterns(existing, patterns) {
        Some(contents) => {
            file.save(&mut filesystem, contents.as_bytes())?;
            String::new()
        }
        None => gitignore::NOTHING_TO_ADD.to_string(),
    };
    Ok(updated(file.name, stdout))
}

/// One of the two files with the templates chosen for it merged in.
struct TemplatesForFile {
    file: RootFile,
    contents: Vec<u8>,
    added: Vec<String>,
    present: Vec<String>,
}

impl TemplatesForFile {
    fn prepare(
        workdir: &Path,
        name: &'static str,
        templates: impl Iterator<Item = Arc<Template>>,
    ) -> Result<Self, Error> {
        let file = RootFile::read(workdir, name)?;
        let mut merged = Self {
            contents: file.contents.clone(),
            file,
            added: Vec::new(),
            present: Vec::new(),
        };
        for template in templates {
            let refused = |_| merged.file.refused("is in an encoding Git cannot read");
            match append(&merged.contents, &template).map_err(refused)? {
                Some(contents) => {
                    merged.contents = contents;
                    merged.added.push(template.name().to_owned());
                }
                None => merged.present.push(template.name().to_owned()),
            }
        }
        Ok(merged)
    }

    fn describe(&self) -> Vec<String> {
        let sentence = |names: &[String], verb: &str| {
            let names = crate::name_summary::elide_names(names, ", ");
            format!("{names} {verb} {}", self.file.name)
        };
        let mut told = Vec::new();
        if !self.added.is_empty() {
            told.push(format!("Added {}", sentence(&self.added, "to")));
        }
        match self.present.len() {
            0 => {}
            1 => told.push(sentence(&self.present, "was already in")),
            _ => told.push(sentence(&self.present, "were already in")),
        }
        told
    }
}

/// Reads and merges every file before the first is written, so what can be
/// refused in advance leaves both alone. The output is the message to show.
pub(super) fn add_templates_in_workdir(
    engine: &Mutex<Filesystem>,
    workdir: &Path,
    templates: &[Arc<Template>],
) -> Result<CommandOutput, Error> {
    let mut filesystem = engine.lock().unwrap_or_else(|e| e.into_inner());
    let prepared = prepare_templates(workdir, templates)?;
    save_templates(&mut filesystem, &prepared)
}

fn prepare_templates(
    workdir: &Path,
    templates: &[Arc<Template>],
) -> Result<Vec<TemplatesForFile>, Error> {
    let mut prepared = Vec::new();
    for file in TemplateFile::ALL {
        let chosen = templates.iter().filter(|template| template.file() == file);
        let mut chosen = chosen.cloned().peekable();
        if chosen.peek().is_some() {
            prepared.push(TemplatesForFile::prepare(workdir, file.name(), chosen)?);
        }
    }
    Ok(prepared)
}

fn save_templates(
    filesystem: &mut Filesystem,
    prepared: &[TemplatesForFile],
) -> Result<CommandOutput, Error> {
    let mut told: Vec<String> = Vec::new();
    for merged in prepared {
        if !merged.added.is_empty()
            && let Err(error) = merged.file.save(filesystem, &merged.contents)
        {
            if told.is_empty() {
                return Err(error);
            }
            let message = format!("{}. {error}", told.join(". "));
            return Err(Error::new(ErrorKind::Backend(message)));
        }
        told.extend(merged.describe());
    }
    let mut message = told.join(". ");
    if told.len() > 1 {
        message.push('.');
    }
    Ok(CommandOutput {
        command: "Add templates".to_owned(),
        stdout: message,
        stderr: String::new(),
        exit_code: Some(0),
    })
}

#[cfg(test)]
mod tests;
